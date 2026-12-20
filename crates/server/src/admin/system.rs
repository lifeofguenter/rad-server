//! Audit log, event log, maintenance, the dashboard and the search.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use reoxide_entity::enums::{AuditAction, MaintenanceKind, Permission};
use reoxide_entity::{
    advertiser, audit_log, banner, campaign, event_log, maintenance_run, manager, rule_set,
    tracker, website, zone,
};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, JoinType, Order, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, RelationTrait, Select,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::access::{Actor, Scope};
use super::error::Error;
use super::links::hidden;
use super::session::{self, Current};
use super::statistics::{Breakdown, Counts, Period, Selection, StatisticsQuery, counts};
use super::timezones::BrowserTimezone;
use super::{contains, view};
use crate::app::App;
use crate::preferences::Preferences;
use crate::timezone::first_moment;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/audit", get(audit))
        .route("/events", get(events))
        .route("/maintenance", get(maintenance))
        .route("/maintenance/priorities", post(update_priorities))
        .route("/maintenance/cache", post(reload))
        .route("/dashboard", get(dashboard))
        .route("/search", get(search))
        .route("/session/object", put(switch_to_object))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct AuditQuery {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub advertiser: Option<i64>,
    pub campaign: Option<i64>,
    pub website: Option<i64>,
    pub zone: Option<i64>,
    pub oldest_first: Option<bool>,
    pub page: Option<u64>,
    pub per_page: Option<u64>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AuditEntry {
    pub id: i64,
    pub at: DateTime<Utc>,
    pub username: String,
    pub action: AuditAction,
    pub context: String,
    pub context_id: i64,
    pub parent_id: Option<i64>,
    pub name: Option<String>,
    /// Values of something new or deleted, or `from` and `to` of what was changed.
    pub fields: BTreeMap<String, serde_json::Value>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AuditPage {
    pub rows: Vec<AuditEntry>,
    pub total: u64,
}

/// Notes are between the manager and itself.
const PRIVATE_OF_MANAGERS: &[&str] = &["comments"];
/// Codes and rules of banners and trackers are too, as nowhere else an advertiser gets to see them.
const HIDDEN_FROM_ADVERTISERS: &[&str] =
    &["comments", "prepend", "append", "rules", "rules_changed_at", "codes", "variables"];

/// Campaigns of the links in these rows that a website may not know the names of. One that has
/// been deleted may have been anonymous too.
async fn anonymous_campaigns(
    db: &impl ConnectionTrait,
    actor: &Actor,
    rows: &[audit_log::Model],
) -> Result<HashSet<i64>, DbErr> {
    if !matches!(actor.scope, Scope::Website { .. }) {
        return Ok(HashSet::new());
    }
    let mut campaigns: HashSet<i64> = rows.iter().filter_map(|row| Some(linked(row)?.1)).collect();
    let open: Vec<i64> = campaign::Entity::find()
        .select_only()
        .column(campaign::Column::Id)
        .filter(campaign::Column::Id.is_in(campaigns.iter().copied()))
        .filter(campaign::Column::Anonymous.eq(false))
        .into_tuple()
        .all(db)
        .await?;
    campaigns.retain(|id| !open.contains(id));
    Ok(campaigns)
}

/// What was linked to zones, and the campaign it belongs to.
fn linked(row: &audit_log::Model) -> Option<(&'static str, i64)> {
    match row.context.as_str() {
        "campaign_zones" => Some(("campaign", row.context_id)),
        "banner_zones" => Some(("banner", row.parent_id?)),
        _ => None,
    }
}

async fn entries(
    db: &impl ConnectionTrait,
    actor: &Actor,
    rows: Vec<audit_log::Model>,
) -> Result<Vec<AuditEntry>, DbErr> {
    let anonymous = anonymous_campaigns(db, actor, &rows).await?;
    Ok(rows.into_iter().map(|row| entry(row, actor, &anonymous)).collect())
}

fn entry(row: audit_log::Model, actor: &Actor, anonymous: &HashSet<i64>) -> AuditEntry {
    let mut fields: BTreeMap<String, serde_json::Value> =
        serde_json::from_value(row.details["fields"].clone()).unwrap_or_default();
    let private = match actor.scope {
        Scope::Admin | Scope::Manager { .. } => &[],
        Scope::Website { .. } => PRIVATE_OF_MANAGERS,
        Scope::Advertiser { .. } => HIDDEN_FROM_ADVERTISERS,
    };
    fields.retain(|name, _| !private.contains(&name.as_str()));
    let mut name = row.details["name"].as_str().map(str::to_owned);
    if let Some((what, campaign)) = linked(&row)
        && let Some(hidden) = hidden(actor, anonymous.contains(&campaign), what, row.context_id)
    {
        fields.remove("name");
        name = Some(hidden);
    }
    AuditEntry {
        id: row.id,
        at: row.at,
        username: row.username,
        action: row.action,
        context: row.context,
        context_id: row.context_id,
        parent_id: row.parent_id,
        name,
        fields,
    }
}

/// The part of the log an account may read.
fn readable(actor: &Actor) -> Result<Select<audit_log::Entity>, Error> {
    actor.require(Permission::UserLogAccess)?;
    let log = audit_log::Entity::find();
    let account = actor.account.id;
    Ok(match actor.scope {
        Scope::Admin => log,
        Scope::Manager { .. } => log.filter(audit_log::Column::AccountId.eq(account)),
        Scope::Advertiser { .. } => log.filter(audit_log::Column::AdvertiserAccountId.eq(account)),
        Scope::Website { .. } => log.filter(audit_log::Column::WebsiteAccountId.eq(account)),
    })
}

async fn audit(
    State(app): State<Arc<App>>,
    actor: Actor,
    BrowserTimezone(timezone): BrowserTimezone,
    Query(query): Query<AuditQuery>,
) -> Result<Json<AuditPage>, Error> {
    use audit_log::Column;
    let db = &app.db;
    let mut log = readable(&actor)?;
    // Days are those of the person looking, like the times on the page.
    let timezone = match timezone {
        Some(timezone) => timezone,
        None => Preferences::load(db, actor.account.id).await?.timezone,
    };
    if let Some(from) = query.from {
        log = log.filter(Column::At.gte(first_moment(from, timezone)));
    }
    if let Some(to) = query.to {
        log = log.filter(Column::At.lt(first_moment(to + Duration::days(1), timezone)));
    }
    if let Some(id) = query.advertiser {
        let account = actor.advertiser(db, id).await?.row.account_id;
        log = log.filter(Column::AdvertiserAccountId.eq(account));
    }
    if let Some(id) = query.website {
        let account = actor.website(db, id).await?.row.account_id;
        log = log.filter(Column::WebsiteAccountId.eq(account));
    }
    let about = |contexts: [&'static str; 3], children: &[&'static str], id: i64| {
        let itself =
            Condition::all().add(Column::Context.is_in(contexts)).add(Column::ContextId.eq(id));
        let below = Condition::all()
            .add(Column::Context.is_in(children.iter().copied()))
            .add(Column::ParentId.eq(id));
        Condition::any().add(itself).add(below)
    };
    if let Some(id) = query.campaign {
        actor.campaign(db, id).await?;
        let contexts = ["campaign", "campaign_zones", "campaign_trackers"];
        log = log.filter(about(contexts, &["banner", "banner_zones"], id));
    }
    if let Some(id) = query.zone {
        actor.zone(db, id).await?;
        log = log.filter(about(["zone"; 3], &[], id));
    }
    let total = log.clone().count(db).await?;
    let order = if query.oldest_first == Some(true) { Order::Asc } else { Order::Desc };
    let (offset, limit) = super::page(query.page, query.per_page, 100, total);
    let rows = log
        .order_by(Column::At, order.clone())
        .order_by(Column::Id, order)
        .limit(limit)
        .offset(offset)
        .all(db)
        .await?;
    Ok(Json(AuditPage { rows: entries(db, &actor, rows).await?, total }))
}

#[derive(Debug, Deserialize)]
struct Page {
    page: Option<u64>,
    per_page: Option<u64>,
}

view!(EventView of event_log::Model {
    id: i64,
    at: DateTime<Utc>,
    kind: String,
    object_id: Option<i64>,
    details: String,
});

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct EventPage {
    pub rows: Vec<EventView>,
    pub total: u64,
}

/// What maintenance has done by itself: emails, and campaigns started and stopped.
async fn events(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<Page>,
) -> Result<Json<EventPage>, Error> {
    actor.admin()?;
    let total = event_log::Entity::find().count(&app.db).await?;
    let (offset, limit) = super::page(query.page, query.per_page, 100, total);
    let rows = event_log::Entity::find()
        .order_by_desc(event_log::Column::Id)
        .limit(limit)
        .offset(offset)
        .all(&app.db)
        .await?;
    Ok(Json(EventPage { rows: rows.into_iter().map(Into::into).collect(), total }))
}

view!(MaintenanceRunView of maintenance_run::Model {
    id: i64,
    kind: MaintenanceKind,
    started_at: DateTime<Utc>,
    ended_at: Option<DateTime<Utc>>,
    updated_to: Option<DateTime<Utc>>,
    error: String,
});

async fn maintenance(
    State(app): State<Arc<App>>,
    actor: Actor,
) -> Result<Json<Vec<MaintenanceRunView>>, Error> {
    actor.admin()?;
    let rows = maintenance_run::Entity::find()
        .order_by_desc(maintenance_run::Column::Id)
        .limit(50)
        .all(&app.db)
        .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn update_priorities(State(app): State<Arc<App>>, actor: Actor) -> Result<StatusCode, Error> {
    actor.admin()?;
    app.request_priorities().await;
    Ok(StatusCode::ACCEPTED)
}

async fn reload(State(app): State<Arc<App>>, actor: Actor) -> Result<StatusCode, Error> {
    actor.admin()?;
    app.publish_change().await;
    Ok(StatusCode::ACCEPTED)
}

/// Days on the dashboard.
const DAYS: i64 = 7;

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct DashboardDay {
    pub day: NaiveDate,
    pub impressions: i64,
    pub clicks: i64,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Dashboard {
    pub days: Vec<DashboardDay>,
    /// Of the same number of days before, up to the same hour.
    pub previous_impressions: i64,
    pub previous_clicks: i64,
    pub has_campaigns: bool,
    pub campaigns: Vec<AuditEntry>,
    pub changes: Vec<AuditEntry>,
}

/// Today and the days before it. Without today, nothing would be seen on the first day.
async fn dashboard(State(app): State<Arc<App>>, actor: Actor) -> Result<Json<Dashboard>, Error> {
    let db = &app.db;
    if !matches!(actor.scope, Scope::Admin | Scope::Manager { .. }) {
        return Err(Error::Forbidden);
    }
    let timezone = Preferences::load(db, actor.account.id).await?.timezone;
    let query = StatisticsQuery {
        by: Breakdown::Day,
        from: None,
        to: None,
        manager: None,
        advertiser: None,
        campaign: None,
        banner: None,
        website: None,
        zone: None,
    };
    let condition = Selection::of(&app, &actor, &query).await?.condition;
    let now = Utc::now().with_timezone(&timezone);
    let today = now.date_naive();
    let first = today - Duration::days(DAYS - 1);
    let period = Period { from: first - Duration::days(DAYS), to: today, timezone };
    let by_day = counts(db, Breakdown::Day, &condition, &period).await?;
    let on = |day: NaiveDate| by_day.get(&day.to_string()).copied().unwrap_or_default();
    // Today is not over yet, so neither is the day it is compared with.
    let last = first - Duration::days(1);
    let last = Period { from: last, to: last, timezone };
    let by_hour = counts(db, Breakdown::Hour, &condition, &last).await?;
    let until_now = by_hour.range(..=format!("{:02}", now.hour())).map(|(_, counts)| *counts);
    let complete = period.from.iter_days().take(DAYS as usize - 1).map(on);
    let previous: Counts = complete.chain(until_now).sum();

    let mut campaigns = campaign::Entity::find().inner_join(advertiser::Entity);
    if let Scope::Manager { id } = actor.scope {
        campaigns = campaigns.filter(advertiser::Column::ManagerId.eq(id));
    }
    let week_ago = Utc::now() - Duration::days(DAYS);
    let recent = || Ok::<_, Error>(readable(&actor)?.filter(audit_log::Column::At.gte(week_ago)));
    use sea_orm::sea_query::{Expr, ExprTrait};
    // Only campaigns that came, went, started or stopped.
    let status = Expr::col(audit_log::Column::Details).cast_as("text").like("%\"status\"%");
    let activity = recent()?
        .filter(audit_log::Column::Context.eq("campaign"))
        .filter(Condition::any().add(audit_log::Column::Action.ne(AuditAction::Update)).add(status))
        .order_by_desc(audit_log::Column::Id)
        .limit(6)
        .all(db)
        .await?;
    let changes = recent()?
        .filter(audit_log::Column::UserId.is_not_null())
        .order_by_desc(audit_log::Column::Id)
        .limit(5)
        .all(db)
        .await?;
    let days = first.iter_days().take(DAYS as usize).map(|day| {
        let Counts { impressions, clicks, .. } = on(day);
        DashboardDay { day, impressions, clicks }
    });
    Ok(Json(Dashboard {
        days: days.collect(),
        previous_impressions: previous.impressions,
        previous_clicks: previous.clicks,
        has_campaigns: campaigns.one(db).await?.is_some(),
        campaigns: entries(db, &actor, activity).await?,
        changes: entries(db, &actor, changes).await?,
    }))
}

#[derive(Debug, Deserialize)]
struct Search {
    query: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ObjectKind {
    Advertiser,
    Campaign,
    Banner,
    Tracker,
    Website,
    Zone,
    RuleSet,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SearchResult {
    pub kind: ObjectKind,
    pub id: i64,
    pub name: String,
    /// Name of what it belongs to.
    pub parent: String,
    pub manager: String,
}

/// Results per kind.
const MAX_RESULTS: u64 = 25;

/// Objects by part of their name, or by id.
async fn search(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(search): Query<Search>,
) -> Result<Json<Vec<SearchResult>>, Error> {
    let of_manager = match actor.scope {
        Scope::Admin => Condition::all(),
        Scope::Manager { id } => Condition::all().add(manager::Column::Id.eq(id)),
        _ => return Err(Error::Forbidden),
    };
    let text = search.query.trim();
    if text.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let db = &app.db;
    let mut results = Vec::new();
    type Row = (i64, String, String, String);
    macro_rules! find {
        ($kind:ident, $entity:ident, $parent:ident, [$($join:expr),*]) => {{
            let mut matches = Condition::any().add(contains(($entity::Entity, $entity::Column::Name), text));
            if let Ok(id) = text.parse::<i64>() {
                matches = matches.add($entity::Column::Id.eq(id));
            }
            let found = $entity::Entity::find()
                .select_only()
                .column($entity::Column::Id)
                .column($entity::Column::Name)
                .column_as($parent::Column::Name, "parent_name")
                .column_as(manager::Column::Name, "manager_name")
                $(.join(JoinType::InnerJoin, $join))*
                .filter(of_manager.clone())
                .filter(matches)
                .order_by_asc($entity::Column::Name)
                .limit(MAX_RESULTS)
                .into_tuple::<Row>()
                .all(db)
                .await?;
            results.extend(found.into_iter().map(|(id, name, parent, manager)| SearchResult {
                kind: ObjectKind::$kind,
                id,
                name,
                parent,
                manager,
            }));
        }};
    }
    use advertiser::Relation::Manager as AdvertiserManager;
    use website::Relation::Manager as WebsiteManager;
    let of_campaign = || campaign::Relation::Advertiser.def();
    find!(Advertiser, advertiser, manager, [AdvertiserManager.def()]);
    find!(Campaign, campaign, advertiser, [of_campaign(), AdvertiserManager.def()]);
    find!(
        Banner,
        banner,
        campaign,
        [banner::Relation::Campaign.def(), of_campaign(), AdvertiserManager.def()]
    );
    find!(
        Tracker,
        tracker,
        advertiser,
        [tracker::Relation::Advertiser.def(), AdvertiserManager.def()]
    );
    find!(Website, website, manager, [WebsiteManager.def()]);
    find!(Zone, zone, website, [zone::Relation::Website.def(), WebsiteManager.def()]);
    Ok(Json(results))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ObjectReference {
    pub kind: ObjectKind,
    pub id: i64,
}

/// Switches to an account of the user that can open an object, for links from emails and from the
/// administrator's search.
async fn switch_to_object(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(object): Json<ObjectReference>,
) -> Result<Json<Current>, Error> {
    use ObjectKind::*;
    let db = &app.db;
    let id = object.id;
    let advertiser_id = match object.kind {
        Advertiser => Some(id),
        Campaign => campaign::Entity::find_by_id(id).one(db).await?.map(|row| row.advertiser_id),
        Tracker => tracker::Entity::find_by_id(id).one(db).await?.map(|row| row.advertiser_id),
        Banner => {
            let found = banner::Entity::find_by_id(id).find_also_related(campaign::Entity);
            found.one(db).await?.and_then(|(_, campaign)| Some(campaign?.advertiser_id))
        }
        Website | Zone | RuleSet => None,
    };
    let website_id = match object.kind {
        Website => Some(id),
        Zone => zone::Entity::find_by_id(id).one(db).await?.map(|row| row.website_id),
        _ => None,
    };
    let found = if let Some(id) = advertiser_id {
        let found = advertiser::Entity::find_by_id(id).find_also_related(manager::Entity);
        found.one(db).await?.map(|(row, manager)| (Some(row.account_id), manager))
    } else if let Some(id) = website_id {
        let found = website::Entity::find_by_id(id).find_also_related(manager::Entity);
        found.one(db).await?.map(|(row, manager)| (Some(row.account_id), manager))
    } else if object.kind == RuleSet {
        let set = rule_set::Entity::find_by_id(id).one(db).await?.ok_or(Error::NotFound)?;
        Some((None, manager::Entity::find_by_id(set.manager_id).one(db).await?))
    } else {
        None
    };
    let Some((own, Some(manager))) = found else { return Err(Error::NotFound) };
    let Actor { user, session, .. } = actor;
    for account_id in [Some(manager.account_id), own].into_iter().flatten() {
        let candidate = Actor::load(db, user.clone(), account_id, session.clone()).await?;
        if let Some(actor) = candidate {
            return session::work_as(&app, actor).await;
        }
    }
    Err(Error::NotFound)
}
