//! Links between campaigns, banners and zones.
//!
//! Rules from Revive's `Admin_DA` and `MAX_Dal_Admin_Zones`. Linking a campaign to a zone also
//! links all its banners that fit. Both links are stored, so that banners added later follow.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use reoxide_core::select::HasOdds;
use reoxide_entity::enums::{BannerKind, BannerStatus, CampaignStatus, Permission, ZoneKind};
use reoxide_entity::{
    ad_stat, advertiser, banner, banner_zone, campaign, campaign_zone, website, zone,
};
use rust_decimal::Decimal;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, QueryTrait, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::access::{Actor, Owned, Owner, Scope};
use super::audit::{self, Subject};
use super::error::Error;
use super::statistics::Counts;
use crate::app::App;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/campaigns/{id}/zones", get(campaign_zones).put(link_campaign_zones))
        .route("/banners/{id}/zones", get(banner_zones).put(link_banner_zones))
        .route("/zones/{id}/links", get(zone_links))
        .route("/zones/{id}/candidates", get(zone_candidates))
        .route(
            "/zones/{id}/campaigns/{campaign}",
            put(link_zone_campaign).delete(unlink_zone_campaign),
        )
        .route("/zones/{id}/banners/{banner}", put(link_zone_banner).delete(unlink_zone_banner))
        .route("/zones/{id}/probabilities", get(probabilities))
}

/// Whether a banner can be shown in a zone, going by kind and size.
pub fn fits(banner: &banner::Model, zone: &zone::Model) -> bool {
    use BannerKind::*;
    let is_page_ad = !matches!(banner.kind, Text | VideoInline | VideoOverlay);
    let is_right_kind = match zone.kind {
        // These have no size.
        ZoneKind::Text => return banner.kind == Text,
        ZoneKind::VideoInline => return banner.kind == VideoInline,
        ZoneKind::VideoOverlay => return banner.kind == VideoOverlay,
        // Mail programs show neither scripts nor drawings.
        ZoneKind::Email => {
            matches!(banner.kind, Image | ExternalImage) && !banner.file.ends_with(".svg")
        }
        ZoneKind::Banner | ZoneKind::Interstitial | ZoneKind::Popup => is_page_ad,
    };
    let is_any_size = banner.width == 0 && banner.height == 0;
    let is_size = |zone: Option<i32>, banner: i32| zone.is_none_or(|length| length == banner);
    is_right_kind
        && (is_any_size
            || (is_size(zone.width, banner.width) && is_size(zone.height, banner.height)))
}

async fn add_banner_zones(
    db: &impl ConnectionTrait,
    pairs: impl IntoIterator<Item = (i64, i64)>,
) -> Result<(), DbErr> {
    let rows: Vec<_> = pairs
        .into_iter()
        .map(|(banner_id, zone_id)| banner_zone::ActiveModel {
            banner_id: Set(banner_id),
            zone_id: Set(zone_id),
            ..Default::default()
        })
        .collect();
    // Postgres takes a limited number of parameters.
    for rows in rows.chunks(1000) {
        let key = [banner_zone::Column::BannerId, banner_zone::Column::ZoneId];
        banner_zone::Entity::insert_many(rows.to_vec())
            .on_conflict(OnConflict::columns(key).do_nothing().to_owned())
            .exec_without_returning(db)
            .await?;
    }
    Ok(())
}

async fn add_campaign_zones(
    db: &impl ConnectionTrait,
    campaign_id: i64,
    zones: &[i64],
) -> Result<(), DbErr> {
    let rows: Vec<_> = zones
        .iter()
        .map(|zone_id| campaign_zone::ActiveModel {
            campaign_id: Set(campaign_id),
            zone_id: Set(*zone_id),
        })
        .collect();
    for rows in rows.chunks(1000) {
        let key = [campaign_zone::Column::CampaignId, campaign_zone::Column::ZoneId];
        campaign_zone::Entity::insert_many(rows.to_vec())
            .on_conflict(OnConflict::columns(key).do_nothing().to_owned())
            .exec_without_returning(db)
            .await?;
    }
    Ok(())
}

async fn banners_of(
    db: &impl ConnectionTrait,
    campaigns: impl IntoIterator<Item = i64>,
) -> Result<Vec<banner::Model>, DbErr> {
    banner::Entity::find()
        .filter(banner::Column::CampaignId.is_in(campaigns))
        .order_by_asc(banner::Column::Name)
        .order_by_asc(banner::Column::Id)
        .all(db)
        .await
}

async fn zones_by_id(
    db: &impl ConnectionTrait,
    ids: impl IntoIterator<Item = i64>,
) -> Result<Vec<zone::Model>, DbErr> {
    zone::Entity::find()
        .filter(zone::Column::Id.is_in(ids))
        .order_by_asc(zone::Column::Id)
        .all(db)
        .await
}

/// Whether another banner of the same campaign is in a zone. Emails show one of them only: the
/// link is the same for all readers, so nobody could tell which banner somebody has clicked.
async fn is_taken(
    db: &impl ConnectionTrait,
    zone_id: i64,
    banner: &banner::Model,
) -> Result<bool, DbErr> {
    // Two people linking banners at the same time have to see each other's link.
    zone::Entity::find_by_id(zone_id).lock_exclusive().one(db).await?;
    let others = banner_zone::Entity::find()
        .inner_join(banner::Entity)
        .filter(banner_zone::Column::ZoneId.eq(zone_id))
        .filter(banner_zone::Column::BannerId.ne(banner.id))
        .filter(banner::Column::CampaignId.eq(banner.campaign_id));
    Ok(others.count(db).await? > 0)
}

/// Brings the links of a new or changed banner in line with what fits it now.
pub async fn relink_banner(db: &impl ConnectionTrait, banner: &banner::Model) -> Result<(), DbErr> {
    let linked: Vec<i64> = banner_zone::Entity::find()
        .select_only()
        .column(banner_zone::Column::ZoneId)
        .filter(banner_zone::Column::BannerId.eq(banner.id))
        .into_tuple()
        .all(db)
        .await?;
    let zones = zones_by_id(db, linked).await?;
    let wrong = zones.iter().filter(|zone| !fits(banner, zone)).map(|zone| zone.id);
    banner_zone::Entity::delete_many()
        .filter(banner_zone::Column::BannerId.eq(banner.id))
        .filter(banner_zone::Column::ZoneId.is_in(wrong))
        .exec(db)
        .await?;
    let by_campaign: Vec<i64> = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::ZoneId)
        .filter(campaign_zone::Column::CampaignId.eq(banner.campaign_id))
        .into_tuple()
        .all(db)
        .await?;
    let zones = zones_by_id(db, by_campaign).await?;
    let mut right = Vec::new();
    for zone in zones.iter().filter(|zone| fits(banner, zone)) {
        if zone.kind != ZoneKind::Email || !is_taken(db, zone.id, banner).await? {
            right.push((banner.id, zone.id));
        }
    }
    add_banner_zones(db, right).await?;
    Ok(())
}

/// Brings the links of a zone in line after its size or kind has changed.
pub async fn relink_zone(
    db: &impl ConnectionTrait,
    before: &zone::Model,
    zone: &zone::Model,
) -> Result<(), Error> {
    let links = banner_zone::Entity::delete_many().filter(banner_zone::Column::ZoneId.eq(zone.id));
    if zone.kind != before.kind && zone.kind == ZoneKind::Email {
        links.exec(db).await?;
        campaign_zone::Entity::delete_many()
            .filter(campaign_zone::Column::ZoneId.eq(zone.id))
            .exec(db)
            .await?;
        return Ok(());
    }
    let linked = banner_zone::Entity::find()
        .filter(banner_zone::Column::ZoneId.eq(zone.id))
        .find_also_related(banner::Entity)
        .all(db)
        .await?;
    let (stay, wrong): (Vec<_>, Vec<_>) =
        linked.into_iter().filter_map(|(_, banner)| banner).partition(|banner| fits(banner, zone));
    let wrong = wrong.iter().map(|banner| banner.id);
    links.filter(banner_zone::Column::BannerId.is_in(wrong)).exec(db).await?;
    let campaigns: Vec<i64> = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::CampaignId)
        .filter(campaign_zone::Column::ZoneId.eq(zone.id))
        .into_tuple()
        .all(db)
        .await?;
    let banners = banners_of(db, campaigns).await?;
    let mut shown: HashSet<i64> = stay.iter().map(|banner| banner.campaign_id).collect();
    let right = banners.iter().filter(|banner| {
        fits(banner, zone) && (zone.kind != ZoneKind::Email || shown.insert(banner.campaign_id))
    });
    add_banner_zones(db, right.map(|banner| (banner.id, zone.id))).await?;
    Ok(())
}

/// Emails cannot rotate ads, so campaigns in an email zone need dates that do not overlap.
async fn check_email_zone(
    db: &impl ConnectionTrait,
    actor: &Actor,
    zone_id: i64,
    campaign: &campaign::Model,
) -> Result<(), Error> {
    let (Some(start), Some(end)) = (campaign.starts_at, campaign.ends_at) else {
        return Err(Error::refused("Campaigns in an email zone need a start and an end date"));
    };
    // Two people linking campaigns at the same time have to see each other's link.
    zone::Entity::find_by_id(zone_id).lock_exclusive().one(db).await?;
    let by_banner = banner_zone::Entity::find()
        .select_only()
        .column(banner::Column::CampaignId)
        .inner_join(banner::Entity)
        .filter(banner_zone::Column::ZoneId.eq(zone_id))
        .into_query();
    let by_campaign = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::CampaignId)
        .filter(campaign_zone::Column::ZoneId.eq(zone_id))
        .into_query();
    let others = campaign::Entity::find()
        .filter(campaign::Column::Id.ne(campaign.id))
        .filter(
            Condition::any()
                .add(campaign::Column::Id.in_subquery(by_banner))
                .add(campaign::Column::Id.in_subquery(by_campaign)),
        )
        .all(db)
        .await?;
    let overlaps = others.iter().find(|other| {
        other.starts_at.is_none_or(|other| other <= end)
            && other.ends_at.is_none_or(|other| other >= start)
    });
    match overlaps {
        Some(other) => Err(Error::refused(format!(
            "The dates overlap with the campaign \"{}\" in the same email zone",
            hidden(actor, other.anonymous, "campaign", other.id).as_ref().unwrap_or(&other.name)
        ))),
        None => Ok(()),
    }
}

/// Checks the dates of a campaign against everything else in the email zones it is linked to.
pub async fn check_email_zones_of(
    db: &impl ConnectionTrait,
    actor: &Actor,
    campaign: &campaign::Model,
) -> Result<(), Error> {
    let by_banner = banner_zone::Entity::find()
        .select_only()
        .column(banner_zone::Column::ZoneId)
        .inner_join(banner::Entity)
        .filter(banner::Column::CampaignId.eq(campaign.id))
        .into_query();
    let by_campaign = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::ZoneId)
        .filter(campaign_zone::Column::CampaignId.eq(campaign.id))
        .into_query();
    let zones = zone::Entity::find()
        .filter(zone::Column::Kind.eq(ZoneKind::Email))
        .filter(
            Condition::any()
                .add(zone::Column::Id.in_subquery(by_banner))
                .add(zone::Column::Id.in_subquery(by_campaign)),
        )
        .all(db)
        .await?;
    for zone in zones {
        check_email_zone(db, actor, zone.id, campaign).await?;
    }
    Ok(())
}

// Zones of a campaign or a banner

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LinkableWebsite {
    pub id: i64,
    pub name: String,
    pub zones: Vec<LinkableZone>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LinkableZone {
    pub id: i64,
    pub name: String,
    pub kind: ZoneKind,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub linked: bool,
    /// Whether there is a banner for it. Campaigns can be linked before.
    pub fits: bool,
    /// What the campaign or banner has achieved there so far.
    pub impressions: i64,
    pub clicks: i64,
    pub conversions: i64,
    pub ecpm: f64,
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct ChangedLinks {
    pub link: Vec<i64>,
    pub unlink: Vec<i64>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LinkResult {
    pub linked: usize,
    pub unlinked: usize,
}

async fn zones_of_manager(
    db: &impl ConnectionTrait,
    manager_id: i64,
) -> Result<Vec<(zone::Model, website::Model)>, DbErr> {
    zone::Entity::find()
        .find_both_related(website::Entity)
        .filter(website::Column::ManagerId.eq(manager_id))
        .order_by_asc(website::Column::Name)
        .order_by_asc(website::Column::Id)
        .order_by_asc(zone::Column::Name)
        .order_by_asc(zone::Column::Id)
        .all(db)
        .await
}

/// A zone with its impressions, clicks, conversions and revenue.
type ZoneSums = (i64, Option<i64>, Option<i64>, Option<i64>, Option<Decimal>);

/// Zones by website: those that fit one of the banners or are linked already, or all of them.
async fn linkable_zones(
    db: &impl ConnectionTrait,
    manager_id: i64,
    banners: &[banner::Model],
    linked: &HashSet<i64>,
    with_unfit: bool,
) -> Result<Vec<LinkableWebsite>, Error> {
    let ids = banners.iter().map(|banner| banner.id);
    let stats: Vec<ZoneSums> = ad_stat::Entity::find()
        .select_only()
        .column(ad_stat::Column::ZoneId)
        .expr_as(sum(ad_stat::Column::Impressions), "impressions")
        .expr_as(sum(ad_stat::Column::Clicks), "clicks")
        .expr_as(sum(ad_stat::Column::Conversions), "conversions")
        .expr_as(ad_stat::Column::Revenue.sum(), "revenue")
        .filter(ad_stat::Column::BannerId.is_in(ids))
        .group_by(ad_stat::Column::ZoneId)
        .into_tuple()
        .all(db)
        .await?;
    let stats: BTreeMap<i64, _> = stats.into_iter().map(|row| (row.0, row)).collect();
    let mut websites: Vec<LinkableWebsite> = Vec::new();
    for (zone, website) in zones_of_manager(db, manager_id).await? {
        let is_linked = linked.contains(&zone.id);
        let fits = banners.iter().any(|banner| fits(banner, &zone));
        if !fits && !is_linked && !with_unfit {
            continue;
        }
        if websites.last().is_none_or(|last| last.id != website.id) {
            let zones = Vec::new();
            websites.push(LinkableWebsite { id: website.id, name: website.name, zones });
        }
        let (_, impressions, clicks, conversions, revenue) =
            stats.get(&zone.id).copied().unwrap_or_default();
        let figures = Counts {
            impressions: impressions.unwrap_or(0),
            clicks: clicks.unwrap_or(0),
            conversions: conversions.unwrap_or(0),
            revenue: revenue.unwrap_or_default(),
            ..Counts::default()
        }
        .figures();
        let last = websites.last_mut().expect("just added");
        last.zones.push(LinkableZone {
            id: zone.id,
            name: zone.name,
            kind: zone.kind,
            width: zone.width,
            height: zone.height,
            linked: is_linked,
            fits,
            impressions: figures.impressions,
            clicks: figures.clicks,
            conversions: figures.conversions,
            ecpm: figures.ecpm,
        });
    }
    Ok(websites)
}

/// Postgres adds up whole numbers as decimals. This keeps them whole.
pub fn sum(column: ad_stat::Column) -> sea_orm::sea_query::SimpleExpr {
    use sea_orm::sea_query::ExprTrait;
    column.sum().cast_as("bigint")
}

async fn campaign_zones(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<LinkableWebsite>>, Error> {
    let manager_id = actor.manager()?;
    actor.campaign(&app.db, id).await?;
    let linked: Vec<i64> = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::ZoneId)
        .filter(campaign_zone::Column::CampaignId.eq(id))
        .into_tuple()
        .all(&app.db)
        .await?;
    let banners = banners_of(&app.db, [id]).await?;
    let linked = linked.into_iter().collect();
    // As in Revive, a campaign can be linked anywhere. Banners that fit follow later.
    Ok(Json(linkable_zones(&app.db, manager_id, &banners, &linked, true).await?))
}

/// The zones with these ids. Fails if the manager lacks one of them.
async fn own_zones(
    db: &impl ConnectionTrait,
    manager_id: i64,
    ids: &[i64],
) -> Result<Vec<zone::Model>, Error> {
    let ids: HashSet<i64> = ids.iter().copied().collect();
    let zones = zone::Entity::find()
        .inner_join(website::Entity)
        .filter(website::Column::ManagerId.eq(manager_id))
        .filter(zone::Column::Id.is_in(ids.iter().copied()))
        .all(db)
        .await?;
    if zones.len() == ids.len() { Ok(zones) } else { Err(Error::NotFound) }
}

#[derive(Serialize)]
struct Links {
    name: String,
    zones: Vec<i64>,
}

async fn audit_links(
    db: &impl ConnectionTrait,
    actor: &Actor,
    subject: Subject,
    name: &str,
    linked: Vec<i64>,
    unlinked: Vec<i64>,
) -> Result<(), DbErr> {
    let links = |zones| Links { name: name.to_owned(), zones };
    if !linked.is_empty() {
        audit::record(db, actor, subject, None, Some(&links(linked))).await?;
    }
    if !unlinked.is_empty() {
        audit::record(db, actor, subject, Some(&links(unlinked)), None).await?;
    }
    Ok(())
}

fn campaign_subject(campaign: &Owned<campaign::Model>) -> Subject {
    let owner = campaign.owner;
    Subject {
        context: "campaign_zones",
        id: campaign.id,
        parent_id: Some(campaign.advertiser_id),
        owner,
    }
}

fn only_one(zone: &zone::Model) -> Error {
    Error::refused(format!(
        "Only one banner of a campaign can be in the email zone \"{}\"",
        zone.name
    ))
}

/// Links a campaign and those of its banners that fit. Others follow when they are added.
async fn link_campaign(
    db: &impl ConnectionTrait,
    actor: &Actor,
    campaign: &campaign::Model,
    zones: &[zone::Model],
) -> Result<(), Error> {
    let banners = banners_of(db, [campaign.id]).await?;
    for zone in zones {
        if zone.kind == ZoneKind::Email {
            check_email_zone(db, actor, zone.id, campaign).await?;
            if banners.iter().filter(|banner| fits(banner, zone)).count() > 1 {
                return Err(only_one(zone));
            }
        }
    }
    let ids: Vec<i64> = zones.iter().map(|zone| zone.id).collect();
    add_campaign_zones(db, campaign.id, &ids).await?;
    let mut pairs = Vec::new();
    for zone in zones {
        let fitting = banners.iter().filter(|banner| fits(banner, zone));
        pairs.extend(fitting.map(|banner| (banner.id, zone.id)));
    }
    add_banner_zones(db, pairs).await?;
    Ok(())
}

async fn unlink_campaign(
    db: &impl ConnectionTrait,
    campaign_id: i64,
    zones: &[i64],
) -> Result<(), DbErr> {
    let banners = banner::Entity::find()
        .select_only()
        .column(banner::Column::Id)
        .filter(banner::Column::CampaignId.eq(campaign_id))
        .into_query();
    banner_zone::Entity::delete_many()
        .filter(banner_zone::Column::ZoneId.is_in(zones.iter().copied()))
        .filter(banner_zone::Column::BannerId.in_subquery(banners))
        .exec(db)
        .await?;
    campaign_zone::Entity::delete_many()
        .filter(campaign_zone::Column::ZoneId.is_in(zones.iter().copied()))
        .filter(campaign_zone::Column::CampaignId.eq(campaign_id))
        .exec(db)
        .await?;
    Ok(())
}

async fn link_campaign_zones(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(change): Json<ChangedLinks>,
) -> Result<Json<LinkResult>, Error> {
    let manager_id = actor.manager()?;
    let campaign = actor.campaign(&app.db, id).await?;
    let db = app.db.begin().await?;
    own_zones(&db, manager_id, &change.unlink).await?;
    unlink_campaign(&db, id, &change.unlink).await?;
    let zones = own_zones(&db, manager_id, &change.link).await?;
    link_campaign(&db, &actor, &campaign, &zones).await?;
    let result = LinkResult { linked: zones.len(), unlinked: change.unlink.len() };
    let subject = campaign_subject(&campaign);
    audit_links(&db, &actor, subject, &campaign.name, change.link, change.unlink).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(result))
}

async fn banner_zones(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<LinkableWebsite>>, Error> {
    let manager_id = actor.manager()?;
    let banner = actor.banner(&app.db, id).await?.row;
    let linked: Vec<i64> = banner_zone::Entity::find()
        .select_only()
        .column(banner_zone::Column::ZoneId)
        .filter(banner_zone::Column::BannerId.eq(id))
        .into_tuple()
        .all(&app.db)
        .await?;
    let linked = linked.into_iter().collect();
    Ok(Json(linkable_zones(&app.db, manager_id, &[banner], &linked, false).await?))
}

fn banner_subject(banner: &Owned<banner::Model>) -> Subject {
    let owner = banner.owner;
    Subject { context: "banner_zones", id: banner.id, parent_id: Some(banner.campaign_id), owner }
}

async fn link_banner(
    db: &impl ConnectionTrait,
    actor: &Actor,
    banner: &banner::Model,
    zones: &[zone::Model],
) -> Result<(), Error> {
    for zone in zones {
        if !fits(banner, zone) {
            return Err(Error::refused(format!(
                "The banner does not fit the zone \"{}\"",
                zone.name
            )));
        }
        if zone.kind == ZoneKind::Email {
            let campaign = campaign::Entity::find_by_id(banner.campaign_id).one(db).await?;
            check_email_zone(db, actor, zone.id, &campaign.ok_or(Error::NotFound)?).await?;
            if is_taken(db, zone.id, banner).await? {
                return Err(only_one(zone));
            }
        }
    }
    add_banner_zones(db, zones.iter().map(|zone| (banner.id, zone.id))).await?;
    Ok(())
}

async fn unlink_banner(
    db: &impl ConnectionTrait,
    banner_id: i64,
    zones: &[i64],
) -> Result<(), DbErr> {
    banner_zone::Entity::delete_many()
        .filter(banner_zone::Column::BannerId.eq(banner_id))
        .filter(banner_zone::Column::ZoneId.is_in(zones.iter().copied()))
        .exec(db)
        .await?;
    Ok(())
}

async fn link_banner_zones(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(change): Json<ChangedLinks>,
) -> Result<Json<LinkResult>, Error> {
    let manager_id = actor.manager()?;
    let banner = actor.banner(&app.db, id).await?;
    let db = app.db.begin().await?;
    own_zones(&db, manager_id, &change.unlink).await?;
    unlink_banner(&db, id, &change.unlink).await?;
    let zones = own_zones(&db, manager_id, &change.link).await?;
    link_banner(&db, &actor, &banner, &zones).await?;
    let result = LinkResult { linked: zones.len(), unlinked: change.unlink.len() };
    let subject = banner_subject(&banner);
    audit_links(&db, &actor, subject, &banner.name, change.link, change.unlink).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(result))
}

// Campaigns and banners of a zone

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ZoneCampaign {
    pub id: i64,
    pub name: String,
    pub advertiser_id: i64,
    pub advertiser: String,
    pub status: CampaignStatus,
    /// Whether new banners of the campaign are linked as well.
    pub linked: bool,
    pub banners: Vec<ZoneBanner>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ZoneBanner {
    pub id: i64,
    pub name: String,
    pub kind: BannerKind,
    pub status: BannerStatus,
    pub width: i32,
    pub height: i32,
    pub linked: bool,
}

/// What somebody may read about an anonymous campaign.
pub fn hidden(actor: &Actor, is_anonymous: bool, what: &str, id: i64) -> Option<String> {
    let is_outsider = matches!(actor.scope, Scope::Advertiser { .. } | Scope::Website { .. });
    (is_anonymous && is_outsider).then(|| format!("Hidden {what} {id}"))
}

/// The zone, if the actor may change its links.
async fn linkable_zone(app: &App, actor: &Actor, id: i64) -> Result<Owned<zone::Model>, Error> {
    let zone = actor.zone(&app.db, id).await?;
    actor.require(Permission::ZoneLink)?;
    Ok(zone)
}

async fn campaigns_for_zone(
    app: &App,
    actor: &Actor,
    zone: &zone::Model,
    only_linked: bool,
) -> Result<Vec<ZoneCampaign>, Error> {
    let manager_id = actor.manager_above()?;
    let linked_banners: Vec<i64> = banner_zone::Entity::find()
        .select_only()
        .column(banner_zone::Column::BannerId)
        .filter(banner_zone::Column::ZoneId.eq(zone.id))
        .into_tuple()
        .all(&app.db)
        .await?;
    let linked_banners: HashSet<i64> = linked_banners.into_iter().collect();
    let linked_campaigns: Vec<i64> = campaign_zone::Entity::find()
        .select_only()
        .column(campaign_zone::Column::CampaignId)
        .filter(campaign_zone::Column::ZoneId.eq(zone.id))
        .into_tuple()
        .all(&app.db)
        .await?;
    let linked_campaigns: HashSet<i64> = linked_campaigns.into_iter().collect();
    let mut campaigns = campaign::Entity::find()
        .find_also_related(advertiser::Entity)
        .filter(advertiser::Column::ManagerId.eq(manager_id));
    if only_linked {
        let by_banner = banner_zone::Entity::find()
            .select_only()
            .column(banner::Column::CampaignId)
            .inner_join(banner::Entity)
            .filter(banner_zone::Column::ZoneId.eq(zone.id))
            .into_query();
        campaigns = campaigns.filter(
            Condition::any()
                .add(campaign::Column::Id.in_subquery(by_banner))
                .add(campaign::Column::Id.is_in(linked_campaigns.iter().copied())),
        );
    }
    let campaigns = campaigns
        .order_by_asc(advertiser::Column::Name)
        .order_by_asc(campaign::Column::Name)
        .order_by_asc(campaign::Column::Id)
        .all(&app.db)
        .await?;
    let ids = campaigns.iter().map(|(campaign, _)| campaign.id);
    let mut banners: BTreeMap<i64, Vec<banner::Model>> = BTreeMap::new();
    for banner in banners_of(&app.db, ids).await? {
        banners.entry(banner.campaign_id).or_default().push(banner);
    }
    let mut found = Vec::new();
    for (campaign, advertiser) in campaigns {
        let all = banners.remove(&campaign.id).unwrap_or_default();
        let hidden = |what, id| hidden(actor, campaign.anonymous, what, id);
        let shown: Vec<ZoneBanner> = all
            .into_iter()
            .filter(|banner| fits(banner, zone) || linked_banners.contains(&banner.id))
            .map(|banner| ZoneBanner {
                id: banner.id,
                name: hidden("banner", banner.id).unwrap_or(banner.name),
                kind: banner.kind,
                status: banner.status,
                width: banner.width,
                height: banner.height,
                linked: linked_banners.contains(&banner.id),
            })
            .collect();
        if !only_linked && shown.is_empty() {
            continue;
        }
        let advertiser = advertiser.map(|row| row.name).unwrap_or_default();
        found.push(ZoneCampaign {
            id: campaign.id,
            advertiser_id: campaign.advertiser_id,
            advertiser: hidden("advertiser", campaign.advertiser_id).unwrap_or(advertiser),
            status: campaign.status,
            linked: linked_campaigns.contains(&campaign.id),
            banners: shown,
            name: hidden("campaign", campaign.id).unwrap_or(campaign.name),
        });
    }
    Ok(found)
}

async fn zone_links(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<ZoneCampaign>>, Error> {
    let zone = linkable_zone(&app, &actor, id).await?;
    Ok(Json(campaigns_for_zone(&app, &actor, &zone, true).await?))
}

async fn zone_candidates(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<ZoneCampaign>>, Error> {
    let zone = linkable_zone(&app, &actor, id).await?;
    Ok(Json(campaigns_for_zone(&app, &actor, &zone, false).await?))
}

/// A campaign of the manager the zone belongs to. Websites may link it, but not open it.
async fn neighbour_campaign(
    app: &App,
    zone: &Owned<zone::Model>,
    id: i64,
) -> Result<Owned<campaign::Model>, Error> {
    let found = campaign::Entity::find_by_id(id).find_also_related(advertiser::Entity);
    match found.one(&app.db).await? {
        Some((row, Some(advertiser))) if advertiser.manager_id == zone.owner.manager_id => {
            let advertiser_account = Some(advertiser.account_id);
            Ok(Owned { row, owner: Owner { advertiser_account, ..zone.owner } })
        }
        _ => Err(Error::NotFound),
    }
}

async fn after_linking(app: &App) {
    app.publish_change().await;
    app.request_priorities().await;
}

async fn link_zone_campaign(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((zone_id, campaign_id)): Path<(i64, i64)>,
) -> Result<StatusCode, Error> {
    let zone = linkable_zone(&app, &actor, zone_id).await?;
    let campaign = neighbour_campaign(&app, &zone, campaign_id).await?;
    let db = app.db.begin().await?;
    link_campaign(&db, &actor, &campaign, std::slice::from_ref(&zone.row)).await?;
    let subject = campaign_subject(&campaign);
    audit_links(&db, &actor, subject, &campaign.name, vec![zone_id], vec![]).await?;
    db.commit().await?;
    after_linking(&app).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink_zone_campaign(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((zone_id, campaign_id)): Path<(i64, i64)>,
) -> Result<StatusCode, Error> {
    let zone = linkable_zone(&app, &actor, zone_id).await?;
    let campaign = neighbour_campaign(&app, &zone, campaign_id).await?;
    let db = app.db.begin().await?;
    unlink_campaign(&db, campaign_id, &[zone_id]).await?;
    let subject = campaign_subject(&campaign);
    audit_links(&db, &actor, subject, &campaign.name, vec![], vec![zone_id]).await?;
    db.commit().await?;
    after_linking(&app).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn neighbour_banner(
    app: &App,
    zone: &Owned<zone::Model>,
    id: i64,
) -> Result<Owned<banner::Model>, Error> {
    let row = banner::Entity::find_by_id(id).one(&app.db).await?.ok_or(Error::NotFound)?;
    let owner = neighbour_campaign(app, zone, row.campaign_id).await?.owner;
    Ok(Owned { row, owner })
}

async fn link_zone_banner(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((zone_id, banner_id)): Path<(i64, i64)>,
) -> Result<StatusCode, Error> {
    let zone = linkable_zone(&app, &actor, zone_id).await?;
    let banner = neighbour_banner(&app, &zone, banner_id).await?;
    let db = app.db.begin().await?;
    link_banner(&db, &actor, &banner, std::slice::from_ref(&zone.row)).await?;
    let subject = banner_subject(&banner);
    audit_links(&db, &actor, subject, &banner.name, vec![zone_id], vec![]).await?;
    db.commit().await?;
    after_linking(&app).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn unlink_zone_banner(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((zone_id, banner_id)): Path<(i64, i64)>,
) -> Result<StatusCode, Error> {
    let zone = linkable_zone(&app, &actor, zone_id).await?;
    let banner = neighbour_banner(&app, &zone, banner_id).await?;
    let db = app.db.begin().await?;
    unlink_banner(&db, banner_id, &[zone_id]).await?;
    let subject = banner_subject(&banner);
    audit_links(&db, &actor, subject, &banner.name, vec![], vec![zone_id]).await?;
    db.commit().await?;
    after_linking(&app).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct ProbableBanner {
    pub id: i64,
    pub name: String,
    pub campaign_id: i64,
    pub campaign: String,
    /// -2 remnant by eCPM, -1 override, 0 remnant, 1 to 10 contract.
    pub priority: i16,
    /// From 0 to 1. Empty for override ads, which go before everything else.
    pub probability: Option<f64>,
    pub campaign_weight: i32,
    pub weight: i32,
    pub has_rules: bool,
    /// Caps of the banner, and those of its campaign, which are set in different places.
    pub banner_caps: bool,
    pub campaign_caps: bool,
}

/// How likely each ad of a zone is to be chosen, if its rules and caps allow it.
async fn probabilities(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<ProbableBanner>>, Error> {
    actor.zone(&app.db, id).await?;
    let snapshot = app.snapshot.load_full();
    let Some(zone) = snapshot.catalog.zones.get(&id) else { return Ok(Json(Vec::new())) };
    let select = &snapshot.config.select;
    let chances: BTreeMap<i64, f64> = reoxide_core::select::probabilities(&zone.pool, select)
        .into_iter()
        .map(|(candidate, chance)| (candidate.odds().ad_id, chance))
        .collect();
    let ids: Vec<i64> = zone.pool.iter().map(|candidate| candidate.odds().ad_id).collect();
    let rows = banner::Entity::find()
        .filter(banner::Column::Id.is_in(ids))
        .find_also_related(campaign::Entity)
        .all(&app.db)
        .await?;
    let mut found: Vec<ProbableBanner> = rows
        .into_iter()
        .filter_map(|(banner, campaign)| {
            let campaign = campaign?;
            let hidden = |what, id| hidden(&actor, campaign.anonymous, what, id);
            Some(ProbableBanner {
                id: banner.id,
                name: hidden("banner", banner.id).unwrap_or(banner.name),
                campaign_id: campaign.id,
                priority: campaign.priority,
                probability: chances.get(&banner.id).copied(),
                campaign_weight: campaign.weight,
                weight: banner.weight,
                has_rules: !banner.rules.0.is_empty(),
                banner_caps: [banner.total_cap, banner.session_cap, banner.block_seconds]
                    .iter()
                    .any(|cap| *cap > 0),
                campaign_caps: [campaign.total_cap, campaign.session_cap, campaign.block_seconds]
                    .iter()
                    .any(|cap| *cap > 0),
                campaign: hidden("campaign", campaign.id).unwrap_or(campaign.name),
            })
        })
        .collect();
    let order = |priority: i16| match priority {
        -1 => 0,
        1..=10 => 11 - priority,
        -2 => 11,
        _ => 12,
    };
    found.sort_by(|a, b| {
        let chance = b.probability.partial_cmp(&a.probability);
        let chance = chance.unwrap_or(std::cmp::Ordering::Equal);
        order(a.priority).cmp(&order(b.priority)).then(chance).then(a.name.cmp(&b.name))
    });
    Ok(Json(found))
}
