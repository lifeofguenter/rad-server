//! Preferences of the current account.

use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use reoxide_entity::account_preference;
use reoxide_entity::enums::AccountKind;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;
use validator::ValidationErrors;

use super::access::Actor;
use super::audit;
use super::campaigns;
use super::error::{Error, problem};
use super::timezones::BrowserTimezone;
use crate::app::App;
use crate::preferences::{AllPreferences, Preferences, TIMEZONE};

pub fn router() -> Router<Arc<App>> {
    Router::new().route("/preferences", get(show).put(update))
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AccountPreferences {
    /// With the timezone of the browser as long as nobody has chosen one.
    pub values: Preferences,
    /// Names of the preferences this account can change.
    pub editable: Vec<String>,
    pub timezones: Vec<&'static str>,
}

/// Which accounts can have a preference of their own, as in Revive's preference pages.
fn is_editable(name: &str, kind: AccountKind) -> bool {
    use AccountKind::*;
    match name {
        "timezone" | "statistics_columns" => matches!(kind, Admin | Manager),
        "contract_ecpm_enabled" => kind == Manager,
        "default_banner_weight" | "default_campaign_weight" => matches!(kind, Admin | Manager),
        "default_banner_image_url" | "default_banner_destination_url" => kind != Advertiser,
        name if name.starts_with("warn_email_admin") => kind == Admin,
        name if name.starts_with("warn_email_manager") => matches!(kind, Admin | Manager),
        name if name.starts_with("warn_email_advertiser") => kind != Website,
        name if name.starts_with("tracker_") => matches!(kind, Admin | Manager),
        _ => true,
    }
}

fn fields(preferences: &Preferences) -> Map<String, Value> {
    match serde_json::to_value(preferences).expect("preferences are plain data") {
        Value::Object(fields) => fields,
        _ => unreachable!("a struct"),
    }
}

fn check(preferences: &Preferences) -> Result<(), ValidationErrors> {
    let mut errors = ValidationErrors::new();
    let mut range = |name: &'static str, value: i64, min: i64, max: i64| {
        if !(min..=max).contains(&value) {
            errors.add(name, problem(format!("Must be between {min} and {max}")));
        }
    };
    range("default_banner_weight", preferences.default_banner_weight.into(), 0, 1_000_000);
    range("default_campaign_weight", preferences.default_campaign_weight.into(), 0, 1_000_000);
    range("week_start_day", preferences.week_start_day.into(), 0, 6);
    range("percentage_decimals", preferences.percentage_decimals.into(), 0, 9);
    let max = 1_000_000_000;
    let p = preferences;
    range("warn_email_admin_impression_limit", p.warn_email_admin_impression_limit, 0, max);
    range("warn_email_manager_impression_limit", p.warn_email_manager_impression_limit, 0, max);
    range(
        "warn_email_advertiser_impression_limit",
        p.warn_email_advertiser_impression_limit,
        0,
        max,
    );
    range("warn_email_admin_day_limit", p.warn_email_admin_day_limit, 0, 1000);
    range("warn_email_manager_day_limit", p.warn_email_manager_day_limit, 0, 1000);
    range("warn_email_advertiser_day_limit", p.warn_email_advertiser_day_limit, 0, 1000);
    let urls = [
        ("default_banner_image_url", &p.default_banner_image_url),
        ("default_banner_destination_url", &p.default_banner_destination_url),
    ];
    for (name, url) in urls {
        if let Err(error) = super::accounts::optional_url(url) {
            errors.add(name, error);
        }
    }
    if p.statistics_columns.is_empty() {
        errors.add("statistics_columns", problem("Select at least one"));
    }
    if !super::trackers::is_offered(p.tracker_default_status) {
        errors.add("tracker_default_status", problem("Not valid"));
    }
    if errors.is_empty() { Ok(()) } else { Err(errors) }
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    BrowserTimezone(detected): BrowserTimezone,
) -> Result<Json<AccountPreferences>, Error> {
    let all = AllPreferences::load_for(&app.db, actor.account.id).await?;
    let mut values = all.of(actor.account.id);
    if let Some(timezone) = detected.filter(|_| !all.has_timezone(actor.account.id)) {
        values.timezone = timezone;
    }
    let names = fields(&values).into_iter().map(|(name, _)| name);
    Ok(Json(AccountPreferences {
        editable: names.filter(|name| is_editable(name, actor.account.kind)).collect(),
        timezones: chrono_tz::TZ_VARIANTS.iter().map(|timezone| timezone.name()).collect(),
        values,
    }))
}

/// Takes any number of preferences. Those equal to what the account inherits are not stored, so
/// that they follow later changes above.
async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    browser: BrowserTimezone,
    Json(changes): Json<Map<String, Value>>,
) -> Result<Json<AccountPreferences>, Error> {
    let all = AllPreferences::load_for(&app.db, actor.account.id).await?;
    let before = all.of(actor.account.id);
    let mut wanted = fields(&before);
    for (name, value) in &changes {
        let known = wanted.get_mut(name).filter(|_| is_editable(name, actor.account.kind));
        *known.ok_or(Error::Forbidden)? = value.clone();
    }
    let wanted = Preferences::deserialize(&Value::Object(wanted))
        .map_err(|error| Error::Malformed(error.to_string()))?;
    check(&wanted)?;

    let inherited = fields(&all.inherited_by(actor.account.id));
    let account_id = actor.account.id;
    let (mut same, mut own) = (Vec::new(), Vec::new());
    for (name, value) in fields(&wanted) {
        if !changes.contains_key(&name) {
            continue;
        }
        // The administrator inherits from nobody but still may want a default back. UTC is a choice
        // like any other, though: without one, the timezone of the next browser would be taken.
        let is_choice = name == TIMEZONE && !all.inherits_timezone(account_id);
        if inherited[&name] == value && !is_choice {
            same.push(name);
        } else {
            own.push(account_preference::ActiveModel {
                account_id: Set(account_id),
                name: Set(name),
                value: Set(value),
            });
        }
    }
    use account_preference::Column;
    let db = app.db.begin().await?;
    account_preference::Entity::delete_many()
        .filter(Column::AccountId.eq(account_id))
        .filter(Column::Name.is_in(same))
        .exec(&db)
        .await?;
    if !own.is_empty() {
        let replace = OnConflict::columns([Column::AccountId, Column::Name])
            .update_column(Column::Value)
            .to_owned();
        account_preference::Entity::insert_many(own)
            .on_conflict(replace)
            .exec_without_returning(&db)
            .await?;
    }
    let subject = audit::Subject {
        context: "preferences",
        id: account_id,
        parent_id: None,
        owner: actor.owner(&db).await?,
    };
    audit::record(&db, &actor, subject, Some(&before), Some(&wanted)).await?;
    let is_ecpm_changed = before.contract_ecpm_enabled != wanted.contract_ecpm_enabled;
    if is_ecpm_changed {
        campaigns::judge_contracts(&db, &actor, actor.manager()?, &wanted).await?;
    }
    db.commit().await?;
    app.publish_change().await;
    if is_ecpm_changed || before.timezone != wanted.timezone {
        app.request_priorities().await;
    }
    show(State(app), actor, browser).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        assert!(check(&Preferences::default()).is_ok());
    }

    #[test]
    fn addresses_columns_and_statuses_are_checked() {
        let preferences = Preferences {
            default_banner_image_url: "not a url".into(),
            default_banner_destination_url: "https://example.com/".into(),
            statistics_columns: Vec::new(),
            tracker_default_status: reoxide_entity::enums::ConversionStatus::Duplicate,
            ..Preferences::default()
        };
        let errors = check(&preferences).unwrap_err();
        let mut names: Vec<_> = errors.field_errors().into_keys().collect();
        names.sort_unstable();
        let expected = ["default_banner_image_url", "statistics_columns", "tracker_default_status"];
        assert_eq!(names, expected);
    }

    #[test]
    fn accounts_only_change_what_concerns_them() {
        use AccountKind::*;
        assert!(is_editable("timezone", Manager));
        assert!(!is_editable("timezone", Advertiser));
        assert!(is_editable("warn_email_advertiser", Advertiser));
        assert!(!is_editable("warn_email_manager_day_limit", Advertiser));
        assert!(!is_editable("warn_email_admin", Manager));
        assert!(!is_editable("contract_ecpm_enabled", Admin));
        assert!(is_editable("hide_inactive", Website));
    }
}
