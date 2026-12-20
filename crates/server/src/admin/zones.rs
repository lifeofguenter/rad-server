//! Zones.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use reoxide_entity::enums::{CampaignStatus, Permission, ZoneKind};
use reoxide_entity::{banner, banner_zone, campaign, campaign_zone, website, zone};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbErr,
    EntityTrait, IntoActiveModel, NotSet, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::Validate;

use super::access::{Actor, Owner, Scope};
use super::audit::{self, Subject};
use super::campaigns::{Caps, set_caps};
use super::error::{Error, Valid};
use super::{Created, links, trimmed};
use crate::app::App;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/zones", get(list).post(create))
        .route("/zones/{id}", get(show).put(update).delete(delete))
        .route("/zones/{id}/advanced", put(update_advanced))
        .route("/zones/{id}/chains", get(chains))
        .route("/zones/{id}/copies", post(copy))
        .route("/zones/{id}/website", put(change_website))
        .route("/zones/{id}/usage", get(usage))
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct ZoneForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    #[validate(length(max = 10000))]
    pub description: String,
    pub kind: ZoneKind,
    /// Empty for any size.
    #[validate(range(min = 1, max = 100_000))]
    pub width: Option<i32>,
    #[validate(range(min = 1, max = 100_000))]
    pub height: Option<i32>,
    #[validate(length(max = 10000))]
    pub comments: String,
}

impl ZoneForm {
    /// Writes the form to a row. Some kinds have no size, and only two can add code of their own.
    fn apply(self, row: &mut zone::ActiveModel) {
        let has_size =
            !matches!(self.kind, ZoneKind::Text | ZoneKind::VideoInline | ZoneKind::VideoOverlay);
        row.width = Set(self.width.filter(|_| has_size));
        row.height = Set(self.height.filter(|_| has_size));
        if !can_append(self.kind) {
            row.prepend = Set(String::new());
            row.append = Set(String::new());
            row.append_always = Set(false);
        }
        if self.kind == ZoneKind::Email {
            row.chain_zone_id = Set(None);
        }
        row.name = Set(self.name);
        row.description = Set(self.description);
        row.kind = Set(self.kind);
        row.comments = Set(self.comments);
        row.updated_at = Set(Utc::now());
    }
}

fn can_append(kind: ZoneKind) -> bool {
    matches!(kind, ZoneKind::Banner | ZoneKind::Text)
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct AdvancedZoneForm {
    /// Zone to use when this one has no ad to show.
    pub chain_zone_id: Option<i64>,
    #[serde(flatten)]
    #[validate(nested)]
    pub caps: Caps,
    pub show_capped_without_cookie: bool,
    #[validate(length(max = 100_000))]
    pub prepend: String,
    #[validate(length(max = 100_000))]
    pub append: String,
    pub append_always: bool,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ZoneView {
    pub id: i64,
    pub website_id: i64,
    pub website: String,
    pub form: ZoneForm,
    pub advanced: AdvancedZoneForm,
}

impl ZoneView {
    fn new(row: zone::Model, website: String) -> Self {
        Self {
            id: row.id,
            website_id: row.website_id,
            website,
            form: ZoneForm {
                name: row.name,
                description: row.description,
                kind: row.kind,
                width: row.width,
                height: row.height,
                comments: row.comments,
            },
            advanced: AdvancedZoneForm {
                chain_zone_id: row.chain_zone_id,
                caps: Caps {
                    total_cap: row.total_cap,
                    session_cap: row.session_cap,
                    block_seconds: row.block_seconds,
                },
                show_capped_without_cookie: row.show_capped_without_cookie,
                prepend: row.prepend,
                append: row.append,
                append_always: row.append_always,
            },
        }
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ZoneItem {
    pub id: i64,
    pub website_id: i64,
    pub website: String,
    pub name: String,
    pub description: String,
    pub kind: ZoneKind,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub banners: i64,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct Filter {
    website_id: Option<i64>,
}

async fn list(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<ZoneItem>>, Error> {
    let condition = match actor.scope {
        Scope::Manager { id } => website::Column::ManagerId.eq(id),
        Scope::Website { id, .. } => website::Column::Id.eq(id),
        _ => return Err(Error::Forbidden),
    };
    let mut condition = Condition::all().add(condition);
    if let Some(id) = filter.website_id {
        condition = condition.add(website::Column::Id.eq(id));
    }
    let rows = zone::Entity::find()
        .find_also_related(website::Entity)
        .filter(condition)
        .order_by_asc(zone::Column::Name)
        .order_by_asc(zone::Column::Id)
        .all(&app.db)
        .await?;
    let links: Vec<(i64, i64)> = banner_zone::Entity::find()
        .select_only()
        .column(banner_zone::Column::ZoneId)
        .expr_as(banner_zone::Column::BannerId.count(), "count")
        .filter(banner_zone::Column::ZoneId.is_in(rows.iter().map(|(zone, _)| zone.id)))
        .group_by(banner_zone::Column::ZoneId)
        .into_tuple()
        .all(&app.db)
        .await?;
    let links: HashMap<i64, i64> = links.into_iter().collect();
    let items = rows.into_iter().map(|(row, website)| ZoneItem {
        banners: links.get(&row.id).copied().unwrap_or(0),
        id: row.id,
        website_id: row.website_id,
        website: website.map(|website| website.name).unwrap_or_default(),
        name: row.name,
        description: row.description,
        kind: row.kind,
        width: row.width,
        height: row.height,
        updated_at: row.updated_at,
    });
    Ok(Json(items.collect()))
}

async fn view(app: &App, actor: &Actor, id: i64) -> Result<Json<ZoneView>, Error> {
    let row = actor.zone(&app.db, id).await?.row;
    let website = actor.website(&app.db, row.website_id).await?.row.name;
    Ok(Json(ZoneView::new(row, website)))
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<ZoneView>, Error> {
    view(&app, &actor, id).await
}

fn subject(row: &zone::Model, owner: Owner) -> Subject {
    Subject { context: "zone", id: row.id, parent_id: Some(row.website_id), owner }
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct NewZone {
    pub website_id: i64,
    #[serde(flatten)]
    #[validate(nested)]
    pub form: ZoneForm,
}

async fn create(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(new): Valid<NewZone>,
) -> Result<Json<Created>, Error> {
    let owner = actor.website(&app.db, new.website_id).await?.owner;
    actor.require(Permission::ZoneAdd)?;
    let db = app.db.begin().await?;
    let mut row = zone::ActiveModel { website_id: Set(new.website_id), ..Default::default() };
    new.form.apply(&mut row);
    let row = row.insert(&db).await?;
    audit::record(&db, &actor, subject(&row, owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<ZoneForm>,
) -> Result<Json<ZoneView>, Error> {
    let before = actor.zone(&app.db, id).await?;
    actor.require(Permission::ZoneEdit)?;
    let db = app.db.begin().await?;
    let mut row = before.row.clone().into_active_model();
    form.apply(&mut row);
    let row = row.update(&db).await?;
    let shape = |row: &zone::Model| (row.kind, row.width, row.height);
    let row = if shape(&row) == shape(&before) {
        row
    } else {
        links::relink_zone(&db, &before, &row).await?;
        end_chains(&db, row).await?
    };
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    view(&app, &actor, id).await
}

/// Whether one zone can stand in for another.
fn can_follow(zone: &zone::Model, chain: &zone::Model) -> bool {
    let fits = |length: Option<i32>, other: Option<i32>| {
        length.is_none() || other.is_none() || length == other
    };
    let has_place = !matches!(zone.kind, ZoneKind::Interstitial | ZoneKind::Popup);
    zone.kind == chain.kind
        && zone.kind != ZoneKind::Email
        && (!has_place || (fits(zone.width, chain.width) && fits(zone.height, chain.height)))
}

/// Ends the chains from and to a zone that no longer fit. Returns the zone as it is then.
async fn end_chains(db: &impl ConnectionTrait, zone: zone::Model) -> Result<zone::Model, DbErr> {
    let before = zone::Entity::find().filter(zone::Column::ChainZoneId.eq(zone.id)).all(db).await?;
    let wrong = before.iter().filter(|before| !can_follow(before, &zone)).map(|before| before.id);
    zone::Entity::update_many()
        .set(zone::ActiveModel { chain_zone_id: Set(None), ..Default::default() })
        .filter(zone::Column::Id.is_in(wrong))
        .exec(db)
        .await?;
    let Some(chain) = zone.chain_zone_id else { return Ok(zone) };
    let chain = zone::Entity::find_by_id(chain).one(db).await?;
    if chain.is_some_and(|chain| can_follow(&zone, &chain)) {
        return Ok(zone);
    }
    let mut zone = zone.into_active_model();
    zone.chain_zone_id = Set(None);
    zone.update(db).await
}

/// Zones that can stand in for a zone: of the same kind, and a size that fits.
async fn possible_chains(
    app: &App,
    actor: &Actor,
    zone: &zone::Model,
) -> Result<Vec<(zone::Model, Option<website::Model>)>, Error> {
    if zone.kind == ZoneKind::Email {
        return Ok(Vec::new());
    }
    let mut chains = zone::Entity::find()
        .find_also_related(website::Entity)
        .filter(zone::Column::Kind.eq(zone.kind))
        .filter(zone::Column::Id.ne(zone.id));
    chains = match actor.scope {
        Scope::Manager { id } => chains.filter(website::Column::ManagerId.eq(id)),
        _ => chains.filter(zone::Column::WebsiteId.eq(zone.website_id)),
    };
    if !matches!(zone.kind, ZoneKind::Interstitial | ZoneKind::Popup) {
        for (column, length) in
            [(zone::Column::Width, zone.width), (zone::Column::Height, zone.height)]
        {
            if let Some(length) = length {
                let fits = Condition::any().add(column.eq(length)).add(column.is_null());
                chains = chains.filter(fits);
            }
        }
    }
    Ok(chains.order_by_asc(zone::Column::Name).all(&app.db).await?)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ChainChoice {
    pub id: i64,
    pub name: String,
    pub website: String,
}

async fn chains(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<ChainChoice>>, Error> {
    let zone = actor.zone(&app.db, id).await?;
    let chains = possible_chains(&app, &actor, &zone).await?;
    let choice = |(zone, website): (zone::Model, Option<website::Model>)| ChainChoice {
        id: zone.id,
        name: zone.name,
        website: website.map(|website| website.name).unwrap_or_default(),
    };
    Ok(Json(chains.into_iter().map(choice).collect()))
}

async fn update_advanced(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<AdvancedZoneForm>,
) -> Result<Json<ZoneView>, Error> {
    let before = actor.zone(&app.db, id).await?;
    actor.require(Permission::ZoneEdit)?;
    let chain = form.chain_zone_id.filter(|_| before.kind != ZoneKind::Email);
    // A website may keep a chain its manager has set to another website.
    if let Some(chain) = chain.filter(|chain| Some(*chain) != before.chain_zone_id) {
        let chains = possible_chains(&app, &actor, &before).await?;
        if !chains.iter().any(|(zone, _)| zone.id == chain) {
            return Err(Error::field("chain_zone_id", "This zone cannot be used"));
        }
    }
    let db = app.db.begin().await?;
    let mut row = before.row.clone().into_active_model();
    row.chain_zone_id = Set(chain);
    set_caps!(row, form.caps);
    row.show_capped_without_cookie = Set(form.show_capped_without_cookie);
    if can_append(before.kind) {
        row.prepend = Set(form.prepend);
        row.append = Set(form.append);
        row.append_always = Set(form.append_always);
    }
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    view(&app, &actor, id).await
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ZoneUsage {
    /// Linked campaigns that have not ended.
    pub campaigns: u64,
}

/// For the question before a zone is deleted.
async fn usage(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<ZoneUsage>, Error> {
    actor.zone(&app.db, id).await?;
    let linked: Vec<i64> = banner_zone::Entity::find()
        .select_only()
        .column(banner::Column::CampaignId)
        .inner_join(banner::Entity)
        .filter(banner_zone::Column::ZoneId.eq(id))
        .into_tuple()
        .all(&app.db)
        .await?;
    let campaigns = campaign::Entity::find()
        .filter(campaign::Column::Id.is_in(linked))
        .filter(campaign::Column::Status.ne(CampaignStatus::Expired))
        .count(&app.db)
        .await?;
    Ok(Json(ZoneUsage { campaigns }))
}

async fn delete(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    let before = actor.zone(&app.db, id).await?;
    actor.require(Permission::ZoneDelete)?;
    actor.require(Permission::ManagerDelete)?;
    let db = app.db.begin().await?;
    audit::record(&db, &actor, subject(&before, before.owner), Some(&before.row), None).await?;
    zone::Entity::delete_by_id(id).exec(&db).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Copies a zone with everything linked to it.
async fn copy(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Created>, Error> {
    let original = actor.zone(&app.db, id).await?;
    actor.require(Permission::ZoneAdd)?;
    let db = app.db.begin().await?;
    let mut row = original.row.clone().into_active_model().reset_all();
    row.id = NotSet;
    row.name = Set(format!("Copy of {}", original.name));
    row.updated_at = Set(Utc::now());
    let row = row.insert(&db).await?;
    let campaigns =
        campaign_zone::Entity::find().filter(campaign_zone::Column::ZoneId.eq(id)).all(&db).await?;
    for link in campaigns {
        let link =
            campaign_zone::ActiveModel { campaign_id: Set(link.campaign_id), zone_id: Set(row.id) };
        link.insert(&db).await?;
    }
    let banners =
        banner_zone::Entity::find().filter(banner_zone::Column::ZoneId.eq(id)).all(&db).await?;
    for link in banners {
        let link = banner_zone::ActiveModel {
            banner_id: Set(link.banner_id),
            zone_id: Set(row.id),
            ..Default::default()
        };
        banner_zone::Entity::insert(link).exec_without_returning(&db).await?;
    }
    audit::record(&db, &actor, subject(&row, original.owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(Created { id: row.id }))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MoveZone {
    pub website_id: i64,
}

async fn change_website(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(target): Json<MoveZone>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let before = actor.zone(&app.db, id).await?;
    actor.website(&app.db, target.website_id).await?;
    let db = app.db.begin().await?;
    let mut row = before.row.clone().into_active_model();
    row.website_id = Set(target.website_id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}
