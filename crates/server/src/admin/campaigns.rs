//! Campaigns.
//!
//! Rules from Revive's `campaign-edit.php` and `DataObjects_Campaigns`.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use reoxide_core::ecpm::Totals;
use reoxide_entity::enums::{CampaignStatus, RevenueType, ZoneKind};
use reoxide_entity::{
    advertiser, banner, banner_zone, campaign, campaign_tracker, campaign_zone, tracker, zone,
};
use rust_decimal::Decimal;
use sea_orm::sea_query::SelectStatement;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbErr,
    EntityTrait, IntoActiveModel, NotSet, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::{Validate, ValidationErrors};

use super::access::{Actor, Owned, Owner, Scope};
use super::audit::{self, Subject};
use super::error::{Error, Valid, problem};
use super::{Created, trimmed};
use crate::app::App;
use crate::maintenance::campaigns::{StopReason, reached, totals};
use crate::maintenance::priorities::ECPM_LEVELS;
use crate::preferences::Preferences;
use crate::timezone::{first_moment, last_moment};

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/campaigns", get(list).post(create))
        .route("/campaigns/status", put(change_status))
        .route("/campaigns/{id}", get(show).put(update).delete(delete))
        .route("/campaigns/{id}/copies", post(copy))
        .route("/campaigns/{id}/advertiser", put(change_advertiser))
}

/// Limits on how often a viewer sees something.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct Caps {
    #[validate(range(min = 0))]
    pub total_cap: i32,
    #[validate(range(min = 0))]
    pub session_cap: i32,
    #[validate(range(min = 0))]
    pub block_seconds: i32,
}

/// Sets the caps of a row, whatever its table.
macro_rules! set_caps {
    ($row:expr, $caps:expr) => {
        $row.total_cap = Set($caps.total_cap);
        $row.session_cap = Set($caps.session_cap);
        $row.block_seconds = Set($caps.block_seconds);
    };
}
pub(crate) use set_caps;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CountedAction {
    Impressions,
    Clicks,
    Conversions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DailyTarget {
    pub action: CountedAction,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct CampaignForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    /// -2 remnant by eCPM, -1 override, 0 remnant, 1 to 10 contract.
    #[validate(range(min = -2, max = 10))]
    pub priority: i16,
    #[validate(range(min = 0, max = 1_000_000))]
    pub weight: i32,
    pub target_impressions: Option<i64>,
    pub target_clicks: Option<i64>,
    pub target_conversions: Option<i64>,
    pub daily_target: Option<DailyTarget>,
    #[ts(type = "string | null")]
    pub revenue: Option<Decimal>,
    pub revenue_type: RevenueType,
    /// First and last day, in the timezone of the account.
    pub starts_on: Option<NaiveDate>,
    pub ends_on: Option<NaiveDate>,
    #[serde(flatten)]
    #[validate(nested)]
    pub caps: Caps,
    pub show_capped_without_cookie: bool,
    pub companion: bool,
    pub anonymous: bool,
    #[validate(length(max = 10000))]
    pub comments: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum InactiveReason {
    NoImpressions,
    NoClicks,
    NoConversions,
    NotStarted,
    Ended,
    NoWeight,
    NoRevenue,
    NoDailyTarget,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CampaignView {
    pub id: i64,
    pub advertiser_id: i64,
    pub advertiser: String,
    pub status: CampaignStatus,
    pub ecpm: f64,
    pub updated_at: DateTime<Utc>,
    pub delivered_impressions: i64,
    pub delivered_clicks: i64,
    pub delivered_conversions: i64,
    pub banners: i64,
    /// Why a campaign that is not running does not run.
    pub inactive_reasons: Vec<InactiveReason>,
    #[serde(flatten)]
    pub form: CampaignForm,
}

/// Whether the campaign competes by eCPM.
fn uses_ecpm(priority: i16, preferences: &Preferences) -> bool {
    priority == -2 || (preferences.contract_ecpm_enabled && ECPM_LEVELS.contains(&priority))
}

/// Whether the campaign could get impressions if nothing else was in the way.
fn lacks(campaign: &campaign::Model, uses_ecpm: bool) -> Option<InactiveReason> {
    let positive = |value: Option<i64>| value.is_some_and(|value| value > 0);
    if uses_ecpm {
        let has_revenue = campaign.revenue.is_some_and(|revenue| revenue > Decimal::ZERO);
        return (!has_revenue).then_some(InactiveReason::NoRevenue);
    }
    if campaign.priority <= 0 {
        return (campaign.weight <= 0).then_some(InactiveReason::NoWeight);
    }
    let daily = [campaign.daily_impressions, campaign.daily_clicks, campaign.daily_conversions];
    let total = [campaign.target_impressions, campaign.target_clicks, campaign.target_conversions];
    let is_spread = campaign.ends_at.is_some() && total.into_iter().any(positive);
    let has_target = daily.into_iter().any(positive) || is_spread;
    (!has_target).then_some(InactiveReason::NoDailyTarget)
}

/// The status that follows from everything else. Revive also starts a paused campaign on its
/// first day. Here it stays paused until somebody activates it.
pub fn status(
    campaign: &campaign::Model,
    delivered: Totals,
    uses_ecpm: bool,
    now: DateTime<Utc>,
) -> CampaignStatus {
    use CampaignStatus::*;
    if campaign.status == Paused {
        return Paused;
    }
    if campaign.ends_at.is_some_and(|end| end < now) || !reached(campaign, delivered).is_empty() {
        return Expired;
    }
    if campaign.starts_at.is_some_and(|start| start > now) {
        return Awaiting;
    }
    if lacks(campaign, uses_ecpm).is_some() { Inactive } else { Running }
}

fn inactive_reasons(
    campaign: &campaign::Model,
    delivered: Totals,
    uses_ecpm: bool,
    now: DateTime<Utc>,
) -> Vec<InactiveReason> {
    if campaign.status == CampaignStatus::Running {
        return Vec::new();
    }
    let mut reasons: Vec<_> = reached(campaign, delivered)
        .into_iter()
        .map(|reason| match reason {
            StopReason::Impressions => InactiveReason::NoImpressions,
            StopReason::Clicks => InactiveReason::NoClicks,
            StopReason::Conversions => InactiveReason::NoConversions,
            StopReason::Date => InactiveReason::Ended,
        })
        .collect();
    if campaign.starts_at.is_some_and(|start| start > now) {
        reasons.push(InactiveReason::NotStarted);
    }
    if campaign.ends_at.is_some_and(|end| end < now) {
        reasons.push(InactiveReason::Ended);
    }
    reasons.extend(lacks(campaign, uses_ecpm));
    reasons
}

impl CampaignForm {
    fn check(&self) -> Result<(), Error> {
        let mut errors = ValidationErrors::new();
        if let (Some(start), Some(end)) = (self.starts_on, self.ends_on)
            && end < start
        {
            errors.add("ends_on", problem("Must not be before the start date"));
        }
        for (name, target) in [
            ("target_impressions", self.target_impressions),
            ("target_clicks", self.target_clicks),
            ("target_conversions", self.target_conversions),
            ("daily_target", self.daily_target.map(|target| target.count)),
        ] {
            if target.is_some_and(|target| target < 0) {
                errors.add(name, problem("Must be at least 0"));
            }
        }
        let is_too_much = |revenue: Decimal| {
            revenue < Decimal::ZERO || revenue >= Decimal::from(100_000_000) || revenue.scale() > 4
        };
        if self.revenue.is_some_and(is_too_much) {
            errors.add("revenue", problem("Not a valid amount"));
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
    }

    /// Writes the form to a row. Values that mean nothing for this kind of campaign are dropped.
    fn apply(mut self, row: &mut campaign::ActiveModel, timezone: Tz) {
        let is_contract = self.priority > 0;
        if !is_contract && self.ends_on.is_some() {
            (self.target_impressions, self.target_clicks) = (None, None);
            self.target_conversions = None;
        }
        // Only what is paid for can be booked.
        match self.revenue_type {
            RevenueType::Cpm => (self.target_clicks, self.target_conversions) = (None, None),
            RevenueType::Cpc => self.target_conversions = None,
            RevenueType::Cpa => {}
            RevenueType::Tenancy => {
                (self.target_impressions, self.target_clicks) = (None, None);
                self.target_conversions = None;
            }
        }
        let has_total = [self.target_impressions, self.target_clicks, self.target_conversions]
            .iter()
            .any(Option::is_some);
        // With an end and a total, maintenance works out what is needed per day.
        if !is_contract || (self.ends_on.is_some() && has_total) {
            self.daily_target = None;
        }
        let daily = |action| {
            self.daily_target
                .filter(|target| target.action == action && target.count > 0)
                .map(|target| target.count)
        };
        row.daily_impressions = Set(daily(CountedAction::Impressions));
        row.daily_clicks = Set(daily(CountedAction::Clicks));
        row.daily_conversions = Set(daily(CountedAction::Conversions));
        row.name = Set(self.name);
        row.priority = Set(self.priority);
        row.weight = Set(if is_contract { 0 } else { self.weight });
        row.target_impressions = Set(self.target_impressions);
        row.target_clicks = Set(self.target_clicks);
        row.target_conversions = Set(self.target_conversions);
        row.revenue = Set(self.revenue.filter(|revenue| *revenue > Decimal::ZERO));
        row.revenue_type = Set(Some(self.revenue_type));
        row.starts_at = Set(self.starts_on.map(|day| first_moment(day, timezone)));
        row.ends_at = Set(self.ends_on.map(|day| last_moment(day, timezone)));
        set_caps!(row, self.caps);
        row.show_capped_without_cookie = Set(self.show_capped_without_cookie);
        row.companion = Set(self.companion);
        row.anonymous = Set(self.anonymous);
        row.comments = Set(self.comments);
        row.updated_at = Set(Utc::now());
    }
}

fn view(
    row: campaign::Model,
    advertiser: String,
    delivered: Totals,
    banners: i64,
    preferences: &Preferences,
) -> CampaignView {
    let reasons =
        inactive_reasons(&row, delivered, uses_ecpm(row.priority, preferences), Utc::now());
    let daily = |action, count: Option<i64>| count.map(|count| DailyTarget { action, count });
    let day = |time: Option<DateTime<Utc>>| {
        time.map(|time| time.with_timezone(&preferences.timezone).date_naive())
    };
    CampaignView {
        id: row.id,
        advertiser_id: row.advertiser_id,
        advertiser,
        status: row.status,
        ecpm: row.ecpm,
        updated_at: row.updated_at,
        delivered_impressions: delivered.impressions,
        delivered_clicks: delivered.clicks,
        delivered_conversions: delivered.conversions,
        banners,
        inactive_reasons: reasons,
        form: CampaignForm {
            daily_target: daily(CountedAction::Impressions, row.daily_impressions)
                .or(daily(CountedAction::Clicks, row.daily_clicks))
                .or(daily(CountedAction::Conversions, row.daily_conversions)),
            priority: row.priority,
            weight: row.weight,
            target_impressions: row.target_impressions,
            target_clicks: row.target_clicks,
            target_conversions: row.target_conversions,
            revenue: row.revenue.map(|revenue| revenue.normalize()),
            revenue_type: row.revenue_type.unwrap_or(RevenueType::Cpm),
            starts_on: day(row.starts_at),
            ends_on: day(row.ends_at),
            caps: Caps {
                total_cap: row.total_cap,
                session_cap: row.session_cap,
                block_seconds: row.block_seconds,
            },
            show_capped_without_cookie: row.show_capped_without_cookie,
            companion: row.companion,
            anonymous: row.anonymous,
            comments: row.comments,
            name: row.name,
        },
    }
}

/// Comments are notes of the manager.
fn hide_internal(actor: &Actor, view: &mut CampaignView) {
    if !matches!(actor.scope, Scope::Manager { .. }) {
        view.form.comments.clear();
    }
}

fn subject(row: &campaign::Model, owner: Owner) -> Subject {
    Subject { context: "campaign", id: row.id, parent_id: Some(row.advertiser_id), owner }
}

async fn preferences(app: &App, actor: &Actor) -> Result<Preferences, DbErr> {
    Preferences::load(&app.db, actor.account.id).await
}

/// How many banners campaigns have. Those without any are missing.
async fn banners_of(
    db: &impl ConnectionTrait,
    campaigns: &[i64],
) -> Result<HashMap<i64, i64>, DbErr> {
    let counts: Vec<(i64, i64)> = banner::Entity::find()
        .select_only()
        .column(banner::Column::CampaignId)
        .expr_as(banner::Column::Id.count(), "count")
        .filter(banner::Column::CampaignId.is_in(campaigns.iter().copied()))
        .group_by(banner::Column::CampaignId)
        .into_tuple()
        .all(db)
        .await?;
    Ok(counts.into_iter().collect())
}

#[derive(Debug, Deserialize)]
pub struct Filter {
    advertiser_id: Option<i64>,
}

async fn list(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<CampaignView>>, Error> {
    let mut campaigns = campaign::Entity::find().find_also_related(advertiser::Entity);
    campaigns = match actor.scope {
        Scope::Manager { id } => campaigns.filter(advertiser::Column::ManagerId.eq(id)),
        Scope::Advertiser { id, .. } => campaigns.filter(advertiser::Column::Id.eq(id)),
        _ => return Err(Error::Forbidden),
    };
    if let Some(id) = filter.advertiser_id {
        campaigns = campaigns.filter(advertiser::Column::Id.eq(id));
    }
    let rows = campaigns
        .order_by_asc(campaign::Column::Name)
        .order_by_asc(campaign::Column::Id)
        .all(&app.db)
        .await?;
    let ids: Vec<i64> = rows.iter().map(|(row, _)| row.id).collect();
    let delivered = totals(&app.db, &ids, Condition::all()).await?;
    let banners = banners_of(&app.db, &ids).await?;
    let preferences = preferences(&app, &actor).await?;
    let views = rows.into_iter().map(|(row, advertiser)| {
        let delivered = delivered.get(&row.id).copied().unwrap_or_default();
        let advertiser = advertiser.map(|row| row.name).unwrap_or_default();
        let banners = banners.get(&row.id).copied().unwrap_or_default();
        let mut view = view(row, advertiser, delivered, banners, &preferences);
        hide_internal(&actor, &mut view);
        view
    });
    Ok(Json(views.collect()))
}

async fn delivered(db: &impl ConnectionTrait, id: i64) -> Result<Totals, DbErr> {
    Ok(totals(db, &[id], Condition::all()).await?.remove(&id).unwrap_or_default())
}

async fn show_one(app: &App, actor: &Actor, id: i64) -> Result<Json<CampaignView>, Error> {
    let campaign = actor.campaign(&app.db, id).await?.row;
    let advertiser = actor.advertiser(&app.db, campaign.advertiser_id).await?.row.name;
    let delivered = delivered(&app.db, id).await?;
    let banners = banners_of(&app.db, &[id]).await?.remove(&id).unwrap_or_default();
    let mut view = view(campaign, advertiser, delivered, banners, &preferences(app, actor).await?);
    hide_internal(actor, &mut view);
    Ok(Json(view))
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<CampaignView>, Error> {
    show_one(&app, &actor, id).await
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct NewCampaign {
    pub advertiser_id: i64,
    #[serde(flatten)]
    #[validate(nested)]
    pub form: CampaignForm,
}

/// Stores a new campaign with the status and the trackers it should have.
async fn insert(
    db: &impl ConnectionTrait,
    actor: &Actor,
    row: campaign::ActiveModel,
    owner: Owner,
    preferences: &Preferences,
) -> Result<campaign::Model, Error> {
    let row = row.insert(db).await?;
    let uses_ecpm = uses_ecpm(row.priority, preferences);
    let status = status(&row, Totals::default(), uses_ecpm, Utc::now());
    let mut changed = row.into_active_model();
    changed.status = Set(status);
    let row = changed.update(db).await?;
    audit::record(db, actor, subject(&row, owner), None, Some(&row)).await?;
    Ok(row)
}

async fn create(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(new): Valid<NewCampaign>,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    new.form.check()?;
    let owner = actor.advertiser(&app.db, new.advertiser_id).await?.owner;
    let preferences = preferences(&app, &actor).await?;
    let (view_window, click_window) = {
        let logging = &app.snapshot.load().settings.logging;
        (logging.view_window, logging.click_window)
    };
    let db = app.db.begin().await?;
    let mut row = campaign::ActiveModel {
        advertiser_id: Set(new.advertiser_id),
        status: Set(CampaignStatus::Running),
        view_window: Set(view_window),
        click_window: Set(click_window),
        ..Default::default()
    };
    new.form.apply(&mut row, preferences.timezone);
    let row = insert(&db, &actor, row, owner, &preferences).await?;
    let trackers = tracker::Entity::find()
        .filter(tracker::Column::AdvertiserId.eq(new.advertiser_id))
        .filter(tracker::Column::LinkCampaigns.eq(true))
        .order_by_asc(tracker::Column::Id)
        .all(&db)
        .await?;
    if let Some(first) = trackers.first() {
        let mut windows = row.clone().into_active_model();
        windows.view_window = Set(first.view_window);
        windows.click_window = Set(first.click_window);
        windows.update(&db).await?;
    }
    for tracker in trackers {
        let link = campaign_tracker::ActiveModel {
            campaign_id: Set(row.id),
            tracker_id: Set(tracker.id),
            status: Set(tracker.status),
        };
        link.insert(&db).await?;
    }
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(Created { id: row.id }))
}

/// Saves changes to a campaign, with the status that follows from them.
async fn save(
    db: &impl ConnectionTrait,
    actor: &Actor,
    before: &Owned<campaign::Model>,
    row: campaign::ActiveModel,
    preferences: &Preferences,
) -> Result<campaign::Model, Error> {
    let row = row.update(db).await?;
    let uses_ecpm = uses_ecpm(row.priority, preferences);
    let status = status(&row, delivered(db, row.id).await?, uses_ecpm, Utc::now());
    let mut changed = row.into_active_model();
    changed.status = Set(status);
    let row = changed.update(db).await?;
    audit::record(db, actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    Ok(row)
}

/// Judges a manager's contract campaigns anew once they compete by eCPM or no longer do. Revive's
/// `updateEcpmEnabledByAgency`.
pub async fn judge_contracts(
    db: &impl ConnectionTrait,
    actor: &Actor,
    manager_id: i64,
    preferences: &Preferences,
) -> Result<(), Error> {
    let campaigns = campaign::Entity::find()
        .inner_join(advertiser::Entity)
        .filter(advertiser::Column::ManagerId.eq(manager_id))
        .filter(campaign::Column::Priority.is_in(ECPM_LEVELS))
        .order_by_asc(campaign::Column::Id)
        .all(db)
        .await?;
    let ids: Vec<i64> = campaigns.iter().map(|campaign| campaign.id).collect();
    let totals = totals(db, &ids, Condition::all()).await?;
    for before in campaigns {
        let delivered = totals.get(&before.id).copied().unwrap_or_default();
        let uses_ecpm = uses_ecpm(before.priority, preferences);
        let status = status(&before, delivered, uses_ecpm, Utc::now());
        if status == before.status {
            continue;
        }
        let owner = actor.advertiser(db, before.advertiser_id).await?.owner;
        let mut row = before.clone().into_active_model();
        row.status = Set(status);
        row.updated_at = Set(Utc::now());
        let row = row.update(db).await?;
        audit::record(db, actor, subject(&row, owner), Some(&before), Some(&row)).await?;
    }
    Ok(())
}

async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<CampaignForm>,
) -> Result<Json<CampaignView>, Error> {
    actor.manager()?;
    form.check()?;
    let before = actor.campaign(&app.db, id).await?;
    let preferences = preferences(&app, &actor).await?;
    let db = app.db.begin().await?;
    let mut row = before.row.clone().into_active_model();
    form.apply(&mut row, preferences.timezone);
    // Lasting changes are judged anew, so a campaign that had ended can run again.
    if before.status != CampaignStatus::Paused {
        row.status = Set(CampaignStatus::Running);
    }
    let row = save(&db, &actor, &before, row, &preferences).await?;
    super::links::check_email_zones_of(&db, &actor, &row).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    show_one(&app, &actor, id).await
}

async fn delete(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    actor.manager_who_deletes()?;
    let before = actor.campaign(&app.db, id).await?;
    // What its banners were shown until now is stored while it is known whose they are.
    app.store_counts().await?;
    let db = app.db.begin().await?;
    audit::record(&db, &actor, subject(&before.row, before.owner), Some(&before.row), None).await?;
    campaign::Entity::delete_by_id(id).exec(&db).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct StatusChange {
    pub ids: Vec<i64>,
    pub active: bool,
}

async fn change_status(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(change): Json<StatusChange>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let preferences = preferences(&app, &actor).await?;
    let db = app.db.begin().await?;
    for id in change.ids {
        let before = actor.campaign(&db, id).await?;
        let mut row = before.row.clone().into_active_model();
        let wanted = if change.active { CampaignStatus::Running } else { CampaignStatus::Paused };
        row.status = Set(wanted);
        row.updated_at = Set(Utc::now());
        save(&db, &actor, &before, row, &preferences).await?;
    }
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Copies a campaign with its banners and links to zones. Email zones are left out: the copy has
/// the same dates, and they show one campaign at a time.
async fn copy(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    let original = actor.campaign(&app.db, id).await?;
    let preferences = preferences(&app, &actor).await?;
    let db = app.db.begin().await?;
    let mut row = original.row.clone().into_active_model().reset_all();
    row.id = NotSet;
    row.name = Set(format!("Copy of {}", original.name));
    row.updated_at = Set(Utc::now());
    if original.status != CampaignStatus::Paused {
        row.status = Set(CampaignStatus::Running);
    }
    let copied = insert(&db, &actor, row, original.owner, &preferences).await?;
    let banners = banner::Entity::find()
        .filter(banner::Column::CampaignId.eq(id))
        .order_by_asc(banner::Column::Id)
        .all(&db)
        .await?;
    let mut copies = HashMap::new();
    for banner in &banners {
        copies.insert(banner.id, copy_banner(&db, banner.clone(), copied.id).await?);
    }
    for banner in &banners {
        // The copy of a video is shown with the copy of its companion.
        let Some(companion) = companion_of(banner) else { continue };
        let companion = copies.get(&companion).map(|companion| companion.id);
        set_companion(&db, copies[&banner.id].clone(), companion).await?;
    }
    let zones: Vec<i64> = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::ZoneId)
        .filter(campaign_zone::Column::CampaignId.eq(id))
        .filter(campaign_zone::Column::ZoneId.not_in_subquery(email_zones()))
        .into_tuple()
        .all(&db)
        .await?;
    for zone_id in zones {
        let link =
            campaign_zone::ActiveModel { campaign_id: Set(copied.id), zone_id: Set(zone_id) };
        link.insert(&db).await?;
    }
    let trackers = campaign_tracker::Entity::find()
        .filter(campaign_tracker::Column::CampaignId.eq(id))
        .all(&db)
        .await?;
    for tracker in trackers {
        let mut link = tracker.into_active_model().reset_all();
        link.campaign_id = Set(copied.id);
        link.insert(&db).await?;
    }
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(Created { id: copied.id }))
}

/// The banner that is shown next to a video.
pub fn companion_of(banner: &banner::Model) -> Option<i64> {
    banner.video.as_ref()?["companion_id"].as_i64()
}

pub async fn set_companion(
    db: &impl ConnectionTrait,
    banner: banner::Model,
    companion: Option<i64>,
) -> Result<(), DbErr> {
    let Some(mut video) = banner.video.clone() else { return Ok(()) };
    video["companion_id"] = companion.into();
    let mut row = banner.into_active_model();
    row.video = Set(Some(video));
    row.update(db).await?;
    Ok(())
}

/// Videos stay behind without their companion if it leaves the campaign.
pub async fn forget_companion(
    db: &impl ConnectionTrait,
    left: &banner::Model,
) -> Result<(), DbErr> {
    let videos = banner::Entity::find()
        .filter(banner::Column::CampaignId.eq(left.campaign_id))
        .filter(banner::Column::Video.is_not_null())
        .all(db)
        .await?;
    for video in videos.into_iter().filter(|video| companion_of(video) == Some(left.id)) {
        set_companion(db, video, None).await?;
    }
    Ok(())
}

fn email_zones() -> SelectStatement {
    zone::Entity::find()
        .select_only()
        .column(zone::Column::Id)
        .filter(zone::Column::Kind.eq(ZoneKind::Email))
        .into_query()
}

/// Copies a banner with its links to zones, except for emails: they show one banner of a campaign.
/// Priorities follow with the next calculation.
pub async fn copy_banner(
    db: &impl ConnectionTrait,
    original: banner::Model,
    campaign_id: i64,
) -> Result<banner::Model, DbErr> {
    let id = original.id;
    let mut row = original.clone().into_active_model().reset_all();
    row.id = NotSet;
    row.campaign_id = Set(campaign_id);
    row.name = Set(format!("Copy of {}", original.name));
    row.direct_priority = Set(0.0);
    row.updated_at = Set(Utc::now());
    let row = row.insert(db).await?;
    let zones: Vec<i64> = banner_zone::Entity::find()
        .select_only()
        .column(banner_zone::Column::ZoneId)
        .filter(banner_zone::Column::BannerId.eq(id))
        .filter(banner_zone::Column::ZoneId.not_in_subquery(email_zones()))
        .into_tuple()
        .all(db)
        .await?;
    for zone_id in zones {
        let link = banner_zone::ActiveModel {
            banner_id: Set(row.id),
            zone_id: Set(zone_id),
            ..Default::default()
        };
        banner_zone::Entity::insert(link).exec_without_returning(db).await?;
    }
    Ok(row)
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MoveCampaign {
    pub advertiser_id: i64,
}

/// Trackers belong to an advertiser, so the campaign loses its links to them.
async fn change_advertiser(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(target): Json<MoveCampaign>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let before = actor.campaign(&app.db, id).await?;
    actor.advertiser(&app.db, target.advertiser_id).await?;
    if before.advertiser_id == target.advertiser_id {
        return Ok(StatusCode::NO_CONTENT);
    }
    let db = app.db.begin().await?;
    campaign_tracker::Entity::delete_many()
        .filter(campaign_tracker::Column::CampaignId.eq(id))
        .exec(&db)
        .await?;
    let mut row = before.row.clone().into_active_model();
    row.advertiser_id = Set(target.advertiser_id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Names of campaigns by id.
pub async fn names(db: &impl ConnectionTrait, ids: &[i64]) -> Result<HashMap<i64, String>, DbErr> {
    let rows: Vec<(i64, String)> = campaign::Entity::find()
        .select_only()
        .column(campaign::Column::Id)
        .column(campaign::Column::Name)
        .filter(campaign::Column::Id.is_in(ids.iter().copied()))
        .into_tuple()
        .all(db)
        .await?;
    Ok(rows.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(time: &str) -> DateTime<Utc> {
        time.parse().unwrap()
    }

    fn campaign(change: impl FnOnce(&mut campaign::Model)) -> campaign::Model {
        let mut row = campaign::Model {
            id: 1,
            advertiser_id: 1,
            name: "Campaign".into(),
            status: CampaignStatus::Running,
            priority: 0,
            weight: 1,
            target_impressions: None,
            target_clicks: None,
            target_conversions: None,
            daily_impressions: None,
            daily_clicks: None,
            daily_conversions: None,
            revenue: None,
            revenue_type: Some(RevenueType::Cpm),
            ecpm: 0.0,
            starts_at: None,
            ends_at: None,
            total_cap: 0,
            session_cap: 0,
            block_seconds: 0,
            show_capped_without_cookie: false,
            companion: false,
            anonymous: false,
            view_window: 0,
            click_window: 0,
            comments: String::new(),
            updated_at: at("2026-01-01T00:00:00Z"),
        };
        change(&mut row);
        row
    }

    #[test]
    fn the_status_follows_from_dates_targets_and_weight() {
        use CampaignStatus::*;
        let now = at("2026-06-15T12:00:00Z");
        let check = |uses_ecpm, impressions, change: &dyn Fn(&mut campaign::Model)| {
            let delivered = Totals { impressions, ..Default::default() };
            status(&campaign(change), delivered, uses_ecpm, now)
        };
        let yesterday = Some(at("2026-06-14T12:00:00Z"));
        let tomorrow = Some(at("2026-06-16T12:00:00Z"));
        assert_eq!(check(false, 0, &|_| {}), Running);
        assert_eq!(check(false, 0, &|row| row.weight = 0), Inactive);
        assert_eq!(check(false, 0, &|row| row.ends_at = yesterday), Expired);
        assert_eq!(check(false, 0, &|row| row.starts_at = tomorrow), Awaiting);
        assert_eq!(check(false, 100, &|row| row.target_impressions = Some(100)), Expired);
        assert_eq!(check(false, 99, &|row| row.target_impressions = Some(100)), Running);
        let paused = |row: &mut campaign::Model| {
            (row.status, row.starts_at) = (Paused, tomorrow);
        };
        assert_eq!(check(false, 0, &paused), Paused, "does not start by itself");
        let contract = |row: &mut campaign::Model| (row.priority, row.weight) = (5, 0);
        assert_eq!(check(false, 0, &contract), Inactive);
        let daily = |row: &mut campaign::Model| {
            contract(row);
            row.daily_clicks = Some(10);
        };
        assert_eq!(check(false, 0, &daily), Running);
        let spread = |row: &mut campaign::Model| {
            contract(row);
            (row.target_impressions, row.ends_at) = (Some(1000), tomorrow);
        };
        assert_eq!(check(false, 0, &spread), Running);
        assert_eq!(check(true, 0, &|_| {}), Inactive, "nothing to compete with");
        assert_eq!(check(true, 0, &|row| row.revenue = Some(Decimal::ONE)), Running);
    }

    #[test]
    fn contracts_compete_by_ecpm_only_on_the_levels_for_it() {
        let enabled = Preferences { contract_ecpm_enabled: true, ..Preferences::default() };
        assert!(uses_ecpm(-2, &Preferences::default()));
        assert!(!uses_ecpm(*ECPM_LEVELS.start(), &Preferences::default()));
        assert!(uses_ecpm(*ECPM_LEVELS.start(), &enabled));
        let other = (1..=10).find(|level| !ECPM_LEVELS.contains(level)).unwrap();
        assert!(!uses_ecpm(other, &enabled));
    }

    #[test]
    fn a_campaign_that_reached_its_targets_says_so() {
        use InactiveReason::*;
        let now = at("2026-06-15T12:00:00Z");
        let reached = campaign(|row| {
            row.status = CampaignStatus::Expired;
            row.target_impressions = Some(100);
            row.target_clicks = Some(10);
            row.target_conversions = Some(1);
        });
        let delivered = Totals { impressions: 100, clicks: 10, conversions: 1 };
        let reasons = inactive_reasons(&reached, delivered, false, now);
        assert_eq!(reasons, [NoImpressions, NoClicks, NoConversions]);
        assert!(inactive_reasons(&campaign(|_| {}), delivered, false, now).is_empty());
    }

    fn problems(json: serde_json::Value) -> Vec<String> {
        let mut all = serde_json::json!({
            "name": "x", "priority": 0, "weight": 3, "revenue_type": "cpm", "total_cap": 0,
            "session_cap": 0, "block_seconds": 0, "show_capped_without_cookie": false,
            "companion": false, "anonymous": false, "comments": "",
        });
        all.as_object_mut().unwrap().extend(json.as_object().unwrap().clone());
        let form: CampaignForm = serde_json::from_value(all).unwrap();
        let errors = match form.check() {
            Err(Error::Invalid(errors)) => errors,
            other => {
                assert!(other.is_ok(), "{other:?}");
                return Vec::new();
            }
        };
        let mut names: Vec<_> =
            errors.field_errors().into_keys().map(|name| name.into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn targets_and_prices_cannot_be_negative_or_absurd() {
        use serde_json::json;
        let negative = json!({
            "target_impressions": -1, "target_clicks": -1, "target_conversions": -1,
            "daily_target": { "action": "impressions", "count": -1 },
        });
        let expected =
            ["daily_target", "target_clicks", "target_conversions", "target_impressions"];
        assert_eq!(problems(negative), expected);
        for revenue in ["-0.01", "100000000", "1.00001"] {
            assert_eq!(problems(json!({ "revenue": revenue })), ["revenue"], "{revenue}");
        }
        assert!(problems(json!({ "revenue": "99999999.9999", "target_clicks": 0 })).is_empty());
    }

    #[test]
    fn campaigns_paid_by_click_book_clicks_but_no_conversions() {
        let row = form(serde_json::json!({
            "revenue_type": "cpc", "target_impressions": 1000, "target_clicks": 10,
            "target_conversions": 1,
        }));
        let booked = (row.target_impressions, row.target_clicks, row.target_conversions);
        assert_eq!(booked, (Set(Some(1000)), Set(Some(10)), Set(None)));
    }

    #[test]
    fn days_are_those_of_the_account() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        let stockholm = Tz::Europe__Stockholm;
        assert_eq!(first_moment(day, stockholm), at("2026-03-28T23:00:00Z"));
        assert_eq!(last_moment(day, stockholm), at("2026-03-29T21:59:59Z"), "clocks change");
        let beirut = NaiveDate::from_ymd_opt(2026, 3, 29).unwrap();
        assert_eq!(first_moment(beirut, Tz::Asia__Beirut), at("2026-03-28T22:00:00Z"));
    }

    fn form(json: serde_json::Value) -> campaign::ActiveModel {
        let mut all = serde_json::json!({
            "name": "x", "priority": 0, "weight": 3, "revenue": "1.5", "revenue_type": "cpm",
            "total_cap": 1, "session_cap": 2, "block_seconds": 3,
            "show_capped_without_cookie": false, "companion": false, "anonymous": false,
            "comments": "",
        });
        all.as_object_mut().unwrap().extend(json.as_object().unwrap().clone());
        let form: CampaignForm = serde_json::from_value(all).unwrap();
        form.check().unwrap();
        let mut row = campaign::ActiveModel { ..Default::default() };
        form.apply(&mut row, Tz::UTC);
        row
    }

    #[test]
    fn values_that_do_not_fit_the_kind_are_dropped() {
        let booked = serde_json::json!({
            "target_impressions": 1000, "target_clicks": 10, "target_conversions": 1,
            "daily_target": { "action": "clicks", "count": 5 },
        });
        let with = |more: serde_json::Value| {
            let mut all = booked.clone();
            all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            form(all)
        };
        let row = with(serde_json::json!({}));
        assert_eq!(row.target_impressions, Set(Some(1000)));
        assert_eq!(row.target_clicks, Set(None), "not paid for");
        assert_eq!(row.daily_clicks, Set(None), "only for contracts");
        assert_eq!((row.weight.clone(), row.total_cap.clone()), (Set(3), Set(1)));

        let row = with(serde_json::json!({ "ends_on": "2026-12-31" }));
        assert_eq!(row.target_impressions, Set(None), "either a date or a number");

        let row = with(serde_json::json!({ "priority": 5, "revenue_type": "cpa" }));
        assert_eq!(row.target_conversions, Set(Some(1)));
        assert_eq!((row.daily_clicks.clone(), row.weight.clone()), (Set(Some(5)), Set(0)));
        let row = with(serde_json::json!({ "priority": 5, "ends_on": "2026-12-31" }));
        assert_eq!(row.daily_clicks, Set(None), "spread over the time that is left");
        let row = with(serde_json::json!({
            "priority": 5, "revenue_type": "tenancy", "ends_on": "2026-12-31"
        }));
        assert_eq!(row.daily_clicks, Set(Some(5)));
    }
}
