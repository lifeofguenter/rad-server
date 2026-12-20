//! Single conversions, and managers judging them.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use reoxide_entity::enums::{AuditAction, ConversionAction, ConversionStatus, TrackerKind};
use reoxide_entity::{
    advertiser, banner, campaign, conversion, conversion_value, tracker, tracker_variable,
    variable_website, website, zone,
};
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbErr,
    EntityTrait, FromQueryResult, IntoActiveModel, JoinType, Order, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, RelationDef, Select, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::access::{Actor, Scope};
use super::error::Error;
use super::links::hidden;
use super::statistics::{Breakdown, Crumb, Period, Selection, StatisticsQuery, facts, key_of};
use crate::app::App;
use crate::maintenance::conversions::{count, uncount};
use crate::preferences::Preferences;
use crate::settings::Settings;

pub fn router() -> Router<Arc<App>> {
    Router::new().route("/conversions", get(list)).route("/conversions/status", put(change_status))
}

#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct ConversionQuery {
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Only this hour of the day.
    pub hour: Option<u32>,
    pub advertiser: Option<i64>,
    pub campaign: Option<i64>,
    pub banner: Option<i64>,
    pub website: Option<i64>,
    pub zone: Option<i64>,
    pub status: Option<ConversionStatus>,
    /// Newest first, unless this is set.
    pub oldest_first: Option<bool>,
    pub page: Option<u64>,
    pub per_page: Option<u64>,
}

impl ConversionQuery {
    pub fn statistics(&self) -> StatisticsQuery {
        StatisticsQuery {
            by: Breakdown::Day,
            from: self.from,
            to: self.to,
            manager: None,
            advertiser: self.advertiser,
            campaign: self.campaign,
            banner: self.banner,
            website: self.website,
            zone: self.zone,
        }
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct NamedValue {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct ConversionView {
    pub id: i64,
    pub converted_at: DateTime<Utc>,
    pub status: ConversionStatus,
    pub kind: TrackerKind,
    pub tracker_id: i64,
    pub tracker: String,
    pub campaign_id: i64,
    pub campaign: String,
    pub banner: String,
    pub website: Option<String>,
    pub zone: Option<String>,
    /// The view or click that led to it.
    pub action: ConversionAction,
    pub action_at: DateTime<Utc>,
    pub ip: String,
    /// What is known about the visitor. Each can be empty.
    pub country: String,
    pub language: String,
    pub host: String,
    pub browser: String,
    pub os: String,
    pub comment: String,
    pub values: Vec<NamedValue>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ConversionPage {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub path: Vec<Crumb>,
    pub rows: Vec<ConversionView>,
    pub total: u64,
}

/// A conversion with the names of everything it belongs to.
#[derive(Debug, Clone, FromQueryResult)]
pub struct Found {
    #[sea_orm(nested)]
    pub conversion: conversion::Model,
    pub tracker_name: String,
    pub tracker_kind: TrackerKind,
    pub advertiser_id: i64,
    pub advertiser_name: String,
    pub campaign_name: String,
    pub is_anonymous: bool,
    pub banner_name: String,
    pub website_id: Option<i64>,
    pub website_name: Option<String>,
    pub zone_name: Option<String>,
}

impl Found {
    /// Replaces the names somebody must not see.
    fn hide(&mut self, actor: &Actor) {
        let is_anonymous = self.is_anonymous;
        let hide = |what: &str, id: i64, name: &mut String| {
            if let Some(hidden) = hidden(actor, is_anonymous, what, id) {
                *name = hidden;
            }
        };
        match actor.scope {
            Scope::Website { .. } => {
                hide("advertiser", self.advertiser_id, &mut self.advertiser_name);
                hide("campaign", self.conversion.campaign_id, &mut self.campaign_name);
                hide("banner", self.conversion.banner_id, &mut self.banner_name);
                hide("tracker", self.conversion.tracker_id, &mut self.tracker_name);
            }
            Scope::Advertiser { .. } => {
                if let (Some(id), Some(name)) = (self.website_id, &mut self.website_name) {
                    hide("website", id, name);
                }
                if let Some(name) = &mut self.zone_name {
                    hide("zone", self.conversion.zone_id, name);
                }
            }
            _ => {}
        }
    }
}

pub fn selected(condition: &Condition, period: &Period) -> Select<conversion::Entity> {
    let tracker: RelationDef = conversion::Entity::belongs_to(tracker::Entity)
        .from(conversion::Column::TrackerId)
        .to(tracker::Column::Id)
        .into();
    facts::<conversion::Entity>(
        conversion::Column::CampaignId,
        conversion::Column::BannerId,
        conversion::Column::ZoneId,
    )
    .join(JoinType::InnerJoin, tracker)
    .filter(condition.clone())
    .filter(conversion::Column::ConvertedAt.gte(period.start()))
    .filter(conversion::Column::ConvertedAt.lt(period.end()))
}

pub fn with_names(conversions: Select<conversion::Entity>) -> Select<conversion::Entity> {
    let name = Expr::col((banner::Entity, banner::Column::Name));
    let banner_name = Func::coalesce([name, Expr::val("Deleted banner")]);
    conversions
        .column_as(tracker::Column::Name, "tracker_name")
        .column_as(tracker::Column::Kind, "tracker_kind")
        .column_as(advertiser::Column::Id, "advertiser_id")
        .column_as(advertiser::Column::Name, "advertiser_name")
        .column_as(campaign::Column::Name, "campaign_name")
        .column_as(campaign::Column::Anonymous, "is_anonymous")
        .expr_as(banner_name, "banner_name")
        .column_as(website::Column::Id, "website_id")
        .column_as(website::Column::Name, "website_name")
        .column_as(zone::Column::Name, "zone_name")
}

pub async fn load(
    db: &impl ConnectionTrait,
    actor: &Actor,
    conversions: Select<conversion::Entity>,
) -> Result<Vec<Found>, DbErr> {
    let mut found = with_names(conversions).into_model::<Found>().all(db).await?;
    for found in &mut found {
        found.hide(actor);
    }
    Ok(found)
}

/// The variables of trackers, as far as the actor may know their values.
pub async fn visible_variables(
    db: &impl ConnectionTrait,
    actor: &Actor,
    trackers: &[i64],
) -> Result<Vec<tracker_variable::Model>, DbErr> {
    let mut variables = tracker_variable::Entity::find()
        .filter(tracker_variable::Column::TrackerId.is_in(trackers.iter().copied()))
        .order_by_asc(tracker_variable::Column::Id)
        .all(db)
        .await?;
    if let Scope::Website { id, .. } = actor.scope {
        // Each variable is shown to all websites but some, or hidden from all but some.
        let exceptions: Vec<i64> = variable_website::Entity::find()
            .select_only()
            .column(variable_website::Column::VariableId)
            .filter(variable_website::Column::WebsiteId.eq(id))
            .into_tuple()
            .all(db)
            .await?;
        variables.retain(|variable| variable.hidden == exceptions.contains(&variable.id));
    }
    Ok(variables)
}

/// Name of a variable as people know it.
pub fn label(variable: &tracker_variable::Model) -> &str {
    if variable.description.is_empty() { &variable.name } else { &variable.description }
}

/// Values of conversions by variable.
pub async fn values_of(
    db: &impl ConnectionTrait,
    conversions: &[i64],
) -> Result<HashMap<i64, HashMap<i64, String>>, DbErr> {
    let mut values: HashMap<i64, HashMap<i64, String>> = HashMap::new();
    for conversions in conversions.chunks(10_000) {
        let rows = conversion_value::Entity::find()
            .filter(conversion_value::Column::ConversionId.is_in(conversions.iter().copied()))
            .all(db)
            .await?;
        for row in rows {
            values.entry(row.conversion_id).or_default().insert(row.variable_id, row.value);
        }
    }
    Ok(values)
}

async fn list(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<ConversionQuery>,
) -> Result<Json<ConversionPage>, Error> {
    if actor.scope == Scope::Admin {
        return Err(Error::Forbidden);
    }
    let db = &app.db;
    let Selection { condition, path } = Selection::of(&app, &actor, &query.statistics()).await?;
    let timezone = Preferences::load(db, actor.account.id).await?.timezone;
    let period = Period::resolve(db, &condition, query.from, query.to, timezone).await?;
    let mut conversions = selected(&condition, &period);
    if let Some(status) = query.status {
        conversions = conversions.filter(conversion::Column::Status.eq(status));
    }
    if let Some(hour) = query.hour {
        use sea_orm::sea_query::ExprTrait;
        let time = Expr::col((conversion::Entity, conversion::Column::ConvertedAt));
        let zone = Expr::col((conversion::Entity, conversion::Column::ZoneId));
        let local = key_of(Breakdown::Hour, time, zone, timezone);
        conversions = conversions.filter(local.eq(format!("{hour:02}")));
    }
    let total = conversions.clone().count(db).await?;
    let order = if query.oldest_first == Some(true) { Order::Asc } else { Order::Desc };
    let (offset, limit) = super::page(query.page, query.per_page, 200, total);
    let conversions = conversions
        .order_by(conversion::Column::ConvertedAt, order.clone())
        .order_by(conversion::Column::Id, order)
        .limit(limit)
        .offset(offset);
    let found = load(db, &actor, conversions).await?;

    let ids: Vec<i64> = found.iter().map(|found| found.conversion.id).collect();
    let trackers: Vec<i64> = found.iter().map(|found| found.conversion.tracker_id).collect();
    let variables = visible_variables(db, &actor, &trackers).await?;
    let mut values = values_of(db, &ids).await?;
    let rows = found.into_iter().map(|found| {
        let mut own = values.remove(&found.conversion.id).unwrap_or_default();
        let of_tracker = variables.iter().filter(|v| v.tracker_id == found.conversion.tracker_id);
        let values = of_tracker.filter_map(|variable| {
            let value = own.remove(&variable.id)?;
            Some(NamedValue { name: label(variable).to_owned(), value })
        });
        ConversionView {
            values: values.collect(),
            id: found.conversion.id,
            converted_at: found.conversion.converted_at,
            status: found.conversion.status,
            kind: found.tracker_kind,
            tracker_id: found.conversion.tracker_id,
            tracker: found.tracker_name,
            campaign_id: found.conversion.campaign_id,
            campaign: found.campaign_name,
            banner: found.banner_name,
            website: found.website_name,
            zone: found.zone_name,
            action: found.conversion.action,
            action_at: found.conversion.action_at,
            ip: found.conversion.ip,
            country: found.conversion.country,
            language: found.conversion.language,
            host: found.conversion.host,
            browser: found.conversion.browser,
            os: found.conversion.os,
            comment: found.conversion.comment,
        }
    });
    Ok(Json(ConversionPage { from: period.from, to: period.to, path, rows: rows.collect(), total }))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewConversionStatus {
    pub id: i64,
    pub status: ConversionStatus,
}

/// Only approved conversions are part of the statistics, so they change along.
async fn change_status(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(changes): Json<Vec<NewConversionStatus>>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let settings = Settings::load(&app.db).await?;
    let db = app.db.begin().await?;
    for change in changes {
        // Maintenance counts conversions too.
        let row = conversion::Entity::find_by_id(change.id).lock_exclusive().one(&db).await?;
        let row = row.ok_or(Error::NotFound)?;
        let owner = actor.campaign(&db, row.campaign_id).await?.owner;
        if row.status == change.status {
            continue;
        }
        let is_approved = change.status == ConversionStatus::Approved;
        let mut changed = row.clone().into_active_model();
        changed.status = Set(change.status);
        changed.updated_at = Set(Utc::now());
        // New conversions are counted once maintenance has checked their values.
        if row.processed && row.counted != is_approved {
            if is_approved {
                count(&db, &settings, &row, &mut changed).await?;
            } else {
                uncount(&db, &settings, &row, &mut changed).await?;
            }
        }
        changed.update(&db).await?;
        let fields = serde_json::json!({ "status": { "from": row.status, "to": change.status } });
        let entry = reoxide_entity::audit_log::ActiveModel {
            user_id: Set(Some(actor.user.id)),
            username: Set(actor.user.username.clone()),
            account_id: Set(owner.manager_account),
            advertiser_account_id: Set(owner.advertiser_account),
            action: Set(AuditAction::Update),
            context: Set("conversion".into()),
            context_id: Set(row.id),
            details: Set(serde_json::json!({ "name": null, "fields": fields })),
            ..Default::default()
        };
        entry.insert(&db).await?;
    }
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
