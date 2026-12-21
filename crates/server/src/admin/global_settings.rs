//! Settings of the whole server, for administrators.

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use reoxide_core::interval::OperationInterval;
use reoxide_entity::ad_stat;
use reoxide_entity::enums::BannerKind;
use sea_orm::{ConnectionTrait, EntityTrait, Iterable, QuerySelect, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;
use validator::{Validate, ValidateEmail, ValidationErrors};

use super::access::Actor;
use super::audit;
use super::error::{Error, Valid, problem};
use super::trackers::YEAR;
use super::trimmed;
use crate::app::App;
use crate::delivery::geo::GeoDatabase;
use crate::maxmind::{self, MaxMind};
use crate::settings::Settings;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/settings", get(show).put(update))
        .route("/settings/geotargeting", get(show_geotargeting).put(update_geotargeting))
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SettingsView {
    pub settings: Settings,
    /// What the server was started with, which cannot be changed here.
    pub delivery_url: String,
    pub admin_url: String,
    pub can_send_email: bool,
    /// Sender of all emails, if the server was started with one. It replaces `from_name` and
    /// `from_address` then.
    pub fixed_sender: Option<String>,
}

fn check(settings: &Settings) -> Result<(), ValidationErrors> {
    let mut errors = ValidationErrors::new();
    let mut require = |name: &'static str, is_valid: bool, message: String| {
        if !is_valid {
            errors.add(name, problem(message));
        }
    };
    let between = |min: f64, max: f64| format!("Must be between {min} and {max}");
    let Settings {
        delivery,
        banners,
        priority,
        cookies,
        fallback,
        email,
        security,
        interface,
        logging,
    } = settings;

    let is_share = |share: f64| (0.0..=1.0).contains(&share);
    let message = between(0.0, 1.0);
    require("ecpm_selection_rate", is_share(delivery.ecpm_selection_rate), message);
    // What is needed for a click is worked out from these.
    let is_ratio = |share: f64| share > 0.0 && share <= 1.0;
    let message = "Must be more than 0 and at most 1";
    require("default_click_ratio", is_ratio(priority.default_click_ratio), message.into());
    let conversion = priority.default_conversion_ratio;
    require("default_conversion_ratio", is_ratio(conversion), message.into());
    let is_rel = delivery.link_rel.len() <= 100
        && delivery.link_rel.bytes().all(|b| b.is_ascii_lowercase() || b == b' ' || b == b'-');
    require("link_rel", is_rel, "Only words, separated by spaces".into());

    let is_any_allowed = BannerKind::iter().any(|kind| !banners.disabled_kinds.contains(&kind));
    require("disabled_kinds", is_any_allowed, "At least one is needed".into());
    for (name, window) in
        [("view_window", logging.view_window), ("click_window", logging.click_window)]
    {
        require(name, (0..=YEAR).contains(&window), between(0.0, f64::from(YEAR)));
    }

    let interval = OperationInterval::new(priority.interval_minutes);
    require("interval_minutes", interval.is_ok(), "Must divide an hour evenly".into());
    let overdelivery = priority.overdelivery_percent;
    require("overdelivery_percent", (0.0..=100.0).contains(&overdelivery), between(0.0, 100.0));
    require("ratio_impressions", priority.ratio_impressions >= 0, "Must not be negative".into());
    require("ratio_days", (1..=365).contains(&priority.ratio_days), between(1.0, 365.0));

    let domain = &cookies.domain;
    let is_domain = domain.len() <= 253
        && domain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    require("domain", is_domain, "Not a valid domain".into());
    let lifetime = 60..=34_560_000;
    let message = between(60.0, 34_560_000.0);
    require("lifetime_seconds", lifetime.contains(&cookies.lifetime_seconds), message);
    require("max_size", (256..=4000).contains(&cookies.max_size), between(256.0, 4000.0));

    let address = &email.from_address;
    let is_address = address.is_empty() || address.validate_email();
    require("from_address", is_address, "Not a valid email address".into());
    let length = security.password_min_length;
    require("password_min_length", (8..=128).contains(&length), between(8.0, 128.0));
    require("application_name", interface.application_name.len() <= 100, "Too long".into());
    for (name, list) in [
        ("ignore_hosts", &logging.ignore_hosts),
        ("ignore_user_agents", &logging.ignore_user_agents),
        ("only_user_agents", &logging.only_user_agents),
    ] {
        // An empty entry would match everybody.
        let is_valid = list.len() <= 1000 && list.iter().all(|entry| !entry.trim().is_empty());
        require(name, is_valid, "Not valid".into());
    }
    for (name, url) in [("image_url", &fallback.image_url), ("support_url", &interface.support_url)]
    {
        if let Err(error) = super::accounts::optional_url(url) {
            errors.add(name, error);
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

fn view(app: &App, settings: Settings) -> SettingsView {
    SettingsView {
        settings,
        delivery_url: app.options.delivery_url.clone(),
        admin_url: app.options.admin_address().to_owned(),
        can_send_email: app.options.smtp_url.is_some(),
        fixed_sender: app.options.smtp_from.as_ref().map(ToString::to_string),
    }
}

/// What the server was started with cannot be changed here.
fn keep_fixed(app: &App, before: &Settings, after: &Settings) -> Result<(), Error> {
    if app.options.smtp_from.is_none() {
        return Ok(());
    }
    let (before, after) = (&before.email, &after.email);
    for (name, is_same) in [
        ("from_name", before.from_name == after.from_name),
        ("from_address", before.from_address == after.from_address),
    ] {
        if !is_same {
            return Err(Error::field(name, FIXED));
        }
    }
    Ok(())
}

/// Why something that the server was started with cannot be changed.
const FIXED: &str = "Set where the server is started";

/// Statistics, forecasts and prices go by the length of the intervals that they were counted in,
/// which their rows do not record. Revive has it in its configuration file.
async fn keep_interval(
    db: &impl ConnectionTrait,
    before: &Settings,
    after: &Settings,
) -> Result<(), Error> {
    if before.priority.interval_minutes == after.priority.interval_minutes {
        return Ok(());
    }
    let counted = ad_stat::Entity::find().select_only().expr(1).into_tuple::<i32>().one(db).await?;
    match counted {
        Some(_) => Err(Error::field("interval_minutes", "Fixed once something is counted")),
        None => Ok(()),
    }
}

async fn show(State(app): State<Arc<App>>, actor: Actor) -> Result<Json<SettingsView>, Error> {
    actor.admin()?;
    let settings = Settings::load(&app.db).await?;
    Ok(Json(view(&app, settings)))
}

/// Takes any part of the settings and leaves the rest as it is.
async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(changes): Json<Map<String, Value>>,
) -> Result<Json<SettingsView>, Error> {
    actor.admin()?;
    let db = app.db.begin().await?;
    let before = Settings::load(&db).await?;
    let mut groups =
        serde_json::to_value(&before).map_err(|error| Error::Internal(error.into()))?;
    let changed: HashSet<String> = changes.keys().cloned().collect();
    for (group, changes) in changes {
        let unknown = || Error::Malformed(format!("There is no setting {group}"));
        let known = groups.get_mut(&group).and_then(Value::as_object_mut).ok_or_else(unknown)?;
        let Value::Object(changes) = changes else { return Err(unknown()) };
        for (name, value) in changes {
            let Some(known) = known.get_mut(&name) else {
                return Err(Error::Malformed(format!("There is no setting {group}.{name}")));
            };
            *known = value;
        }
    }
    let settings =
        Settings::deserialize(&groups).map_err(|error| Error::Malformed(error.to_string()))?;
    check(&settings)?;
    keep_fixed(&app, &before, &settings)?;
    keep_interval(&db, &before, &settings).await?;
    settings.save_groups(&db, |group| changed.contains(group)).await?;
    let subject = audit::Subject {
        context: "settings",
        id: 0,
        parent_id: None,
        owner: actor.owner(&db).await?,
    };
    audit::record(&db, &actor, subject, Some(&before), Some(&settings)).await?;
    db.commit().await?;
    app.publish_change().await;
    // Whoever saved them sees the result at once. Other servers follow shortly.
    if let Err(error) = app.reload().await {
        tracing::warn!(%error, "new settings are used with the next change");
    }
    if before.priority != settings.priority || before.delivery != settings.delivery {
        app.request_priorities().await;
    }
    Ok(Json(view(&app, settings)))
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct GeotargetingView {
    pub databases: Vec<GeoDatabase>,
    pub account_id: String,
    /// The key itself stays here.
    pub has_license_key: bool,
    pub checked_at: Option<DateTime<Utc>>,
    /// Why there was no newer database the last time.
    pub problem: String,
    /// Whether the server was started with the account, which cannot be changed here then.
    pub is_fixed: bool,
}

/// An account at MaxMind. Without one, its database is removed.
#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct GeotargetingForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(max = 100))]
    pub account_id: String,
    /// Empty to keep the one that is there.
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(max = 100))]
    pub license_key: String,
}

async fn show_geotargeting(
    State(app): State<Arc<App>>,
    actor: Actor,
) -> Result<Json<GeotargetingView>, Error> {
    actor.admin()?;
    let maxmind = MaxMind::load(&app.db).await?;
    let fixed = app.options.maxmind_account();
    // An account that has not been tried yet has no time and no problem.
    let is_tried = fixed.is_none_or(|(id, _)| id == maxmind.account_id) && maxmind.is_set();
    Ok(Json(GeotargetingView {
        databases: app.geo.load().describe(),
        has_license_key: fixed.is_some() || maxmind.is_set(),
        checked_at: is_tried.then_some(maxmind.checked_at),
        account_id: fixed.map_or(maxmind.account_id, |(id, _)| id.to_owned()),
        problem: if is_tried { maxmind.problem } else { String::new() },
        is_fixed: fixed.is_some(),
    }))
}

/// Downloads the database before it answers, so whoever enters the account sees that it works.
async fn update_geotargeting(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(form): Valid<GeotargetingForm>,
) -> Result<Json<GeotargetingView>, Error> {
    #[derive(Serialize)]
    struct Audited<'a> {
        maxmind_account_id: &'a str,
    }
    actor.admin()?;
    if app.options.maxmind_account().is_some() {
        return Err(Error::Refused(FIXED.into()));
    }
    let before = MaxMind::load(&app.db).await?;
    if form.account_id.is_empty() {
        if !form.license_key.is_empty() {
            return Err(Error::field("account_id", "Required"));
        }
        maxmind::remove(&app, before.clone()).await?;
    } else {
        let known = || maxmind::license_key(&app, &before);
        let key = Some(form.license_key).filter(|key| !key.is_empty()).or_else(known);
        let key = key.ok_or_else(|| Error::field("license_key", "Required"))?;
        let maxmind = MaxMind { account_id: form.account_id.clone(), ..before.clone() };
        maxmind::update(&app, maxmind, &key).await.map_err(|error| {
            tracing::warn!(error = format!("{error:#}"), "no GeoIP database");
            Error::field("license_key", maxmind::explain(&error))
        })?;
    }
    if before.account_id != form.account_id {
        let subject = audit::Subject {
            context: "settings",
            id: 0,
            parent_id: None,
            owner: actor.owner(&app.db).await?,
        };
        let before = Audited { maxmind_account_id: &before.account_id };
        let after = Audited { maxmind_account_id: &form.account_id };
        audit::record(&app.db, &actor, subject, Some(&before), Some(&after)).await?;
    }
    app.reload().await?;
    show_geotargeting(State(app), actor).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(check(&Settings::default()).is_ok());
    }

    #[test]
    fn values_that_would_break_delivery_are_refused() {
        let wrong = |change: fn(&mut Settings), field: &str| {
            let mut settings = Settings::default();
            change(&mut settings);
            let errors = check(&settings).unwrap_err();
            assert!(errors.field_errors().contains_key(field), "{field}");
        };
        wrong(|s| s.priority.interval_minutes = 7, "interval_minutes");
        wrong(|s| s.priority.interval_minutes = 0, "interval_minutes");
        wrong(|s| s.delivery.ecpm_selection_rate = f64::NAN, "ecpm_selection_rate");
        wrong(|s| s.delivery.link_rel = "x' onload='".into(), "link_rel");
        wrong(|s| s.cookies.domain = "a;b".into(), "domain");
        wrong(|s| s.logging.ignore_user_agents = vec![" ".into()], "ignore_user_agents");
        wrong(|s| s.fallback.image_url = "javascript:1".into(), "image_url");
    }

    #[test]
    fn values_have_limits_on_their_length() {
        let wrong = |change: fn(&mut Settings), field: &str| {
            let mut settings = Settings::default();
            change(&mut settings);
            let errors = check(&settings).unwrap_err();
            assert_eq!(errors.field_errors().into_keys().collect::<Vec<_>>(), [field]);
        };
        wrong(|s| s.delivery.link_rel = "a".repeat(101), "link_rel");
        wrong(|s| s.cookies.domain = "a".repeat(254), "domain");
        wrong(|s| s.cookies.domain = "ads example.com".into(), "domain");
        wrong(|s| s.logging.ignore_hosts = vec!["192.0.2.1".into(); 1001], "ignore_hosts");
        let mut settings = Settings::default();
        settings.delivery.link_rel = "a".repeat(100);
        settings.cookies.domain = "a".repeat(253);
        settings.logging.ignore_hosts = vec!["192.0.2.1".into(); 1000];
        assert!(check(&settings).is_ok());
        settings.cookies.domain = ".ads-1.example.com".into();
        assert!(check(&settings).is_ok());
    }
}
