//! Starts campaigns on their date and stops them at their end or when they reach a target.
//!
//! Rules from Revive's `manageCampaigns`.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use reoxide_core::ecpm::Totals;
use reoxide_entity::enums::{AuditAction, CampaignStatus};
use reoxide_entity::{ad_stat, advertiser, audit_log, campaign, event_log, manager};
use sea_orm::sea_query::{Expr, ExprTrait};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait,
    DatabaseConnection, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Name in the audit log for what nobody did by hand.
const MAINTENANCE: &str = "Maintenance";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StopReason {
    Impressions,
    Clicks,
    Conversions,
    Date,
}

/// Something people may want to know about by email.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Started(i64),
    Stopped(i64, Vec<StopReason>),
}

const STARTED: &str = "campaign_started";
const STOPPED: &str = "campaign_stopped";

/// What has happened since a moment. It comes from the log, so that it is not lost if something
/// fails before the emails are written.
pub async fn notices(
    db: &impl ConnectionTrait,
    since: DateTime<Utc>,
) -> Result<Vec<Notice>, DbErr> {
    let events = event_log::Entity::find()
        .filter(event_log::Column::Kind.is_in([STARTED, STOPPED]))
        .filter(event_log::Column::At.gt(since))
        .order_by_asc(event_log::Column::Id)
        .all(db)
        .await?;
    let notice = |event: event_log::Model| {
        let id = event.object_id?;
        if event.kind == STARTED {
            return Some(Notice::Started(id));
        }
        Some(Notice::Stopped(id, serde_json::from_str(&event.details).unwrap_or_default()))
    };
    Ok(events.into_iter().filter_map(notice).collect())
}

/// Events of each campaign, over its whole life or within a period. Revive forgets what banners
/// delivered that are gone by now, so the campaign delivers it again. Here it stays counted.
pub async fn totals(
    db: &impl ConnectionTrait,
    campaigns: &[i64],
    period: Condition,
) -> Result<HashMap<i64, Totals>, DbErr> {
    let sum =
        |column: ad_stat::Column| Expr::col((ad_stat::Entity, column)).sum().cast_as("bigint");
    let rows: Vec<(i64, i64, i64, i64)> = ad_stat::Entity::find()
        .select_only()
        .column(ad_stat::Column::CampaignId)
        .expr_as(sum(ad_stat::Column::Impressions), "impressions")
        .expr_as(sum(ad_stat::Column::Clicks), "clicks")
        .expr_as(sum(ad_stat::Column::Conversions), "conversions")
        .filter(ad_stat::Column::CampaignId.is_in(campaigns.iter().copied()))
        .filter(period)
        .group_by(ad_stat::Column::CampaignId)
        .into_tuple()
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, impressions, clicks, conversions)| {
            (id, Totals { impressions, clicks, conversions })
        })
        .collect())
}

/// The targets a campaign has reached.
fn reached(campaign: &campaign::Model, totals: Totals) -> Vec<StopReason> {
    [
        (campaign.target_impressions, totals.impressions, StopReason::Impressions),
        (campaign.target_clicks, totals.clicks, StopReason::Clicks),
        (campaign.target_conversions, totals.conversions, StopReason::Conversions),
    ]
    .into_iter()
    .filter(|(target, total, _)| target.is_some_and(|target| target > 0 && *total >= target))
    .map(|(_, _, reason)| reason)
    .collect()
}

/// Why a campaign stops: the targets it has reached, and its end.
pub fn stop_reasons(
    campaign: &campaign::Model,
    totals: Totals,
    now: DateTime<Utc>,
) -> Vec<StopReason> {
    let mut reasons = reached(campaign, totals);
    if campaign.ends_at.is_some_and(|end| now > end) {
        reasons.push(StopReason::Date);
    }
    reasons
}

pub async fn update(db: &DatabaseConnection, now: DateTime<Utc>) -> Result<(), DbErr> {
    use campaign::Column::{
        EndsAt, Id, Priority, StartsAt, Status, TargetClicks, TargetConversions, TargetImpressions,
        Weight,
    };
    let running = Condition::all().add(Status.eq(CampaignStatus::Running)).add(
        Condition::any()
            .add(EndsAt.is_not_null())
            .add(TargetImpressions.gt(0))
            .add(TargetClicks.gt(0))
            .add(TargetConversions.gt(0)),
    );
    // Campaigns that compete by eCPM alone need no weight.
    let can_run = Condition::any().add(Weight.gt(0)).add(Priority.gt(0)).add(Priority.eq(-2));
    let due = Condition::all()
        .add(Status.eq(CampaignStatus::Awaiting))
        .add(StartsAt.lte(now))
        .add(can_run)
        .add(Condition::any().add(EndsAt.is_null()).add(EndsAt.gte(now)));
    let campaigns = campaign::Entity::find()
        .filter(Condition::any().add(running).add(due))
        .order_by_asc(Id)
        .all(db)
        .await?;
    let ids: Vec<i64> = campaigns.iter().map(|campaign| campaign.id).collect();
    let totals = totals(db, &ids, Condition::all()).await?;

    for campaign in campaigns {
        let delivered = totals.get(&campaign.id).copied().unwrap_or_default();
        let reasons = stop_reasons(&campaign, delivered, now);
        if campaign.status == CampaignStatus::Awaiting {
            // Only those that have not ended yet are due.
            if reasons.is_empty() {
                set_status(db, campaign, CampaignStatus::Running, STARTED, &reasons).await?;
            }
            continue;
        }
        if !reasons.is_empty() {
            set_status(db, campaign, CampaignStatus::Expired, STOPPED, &reasons).await?;
        }
    }
    Ok(())
}

/// Does nothing if somebody has paused the campaign since it was loaded.
async fn set_status(
    db: &DatabaseConnection,
    campaign: campaign::Model,
    status: CampaignStatus,
    event: &str,
    reasons: &[StopReason],
) -> Result<(), DbErr> {
    let campaign::Model { id, status: before, .. } = campaign;
    let db = db.begin().await?;
    let mut changed = campaign::Entity::update_many()
        .set(campaign::ActiveModel { status: Set(status), ..Default::default() })
        .filter(campaign::Column::Id.eq(id))
        .filter(campaign::Column::Status.eq(before))
        .exec_with_returning(&db)
        .await?;
    // As it is now: it may have moved to another advertiser since it was loaded.
    let Some(campaign) = changed.pop() else { return db.rollback().await };
    let event = event_log::ActiveModel {
        // By the same clock as the runs, which `notices` compares it with.
        at: Set(Utc::now()),
        kind: Set(event.into()),
        object_id: Set(Some(id)),
        details: Set(serde_json::to_string(reasons).expect("a list of names")),
        ..Default::default()
    };
    event.insert(&db).await?;
    // The update holds the campaign, so neither can go before the end: deleting either one deletes
    // the campaign too.
    let owner = advertiser::Entity::find_by_id(campaign.advertiser_id)
        .find_both_related(manager::Entity)
        .one(&db)
        .await?;
    let (advertiser, manager) = owner.ok_or(DbErr::RecordNotFound("its advertiser".into()))?;
    let fields = json!({ "status": { "from": before, "to": status } });
    let entry = audit_log::ActiveModel {
        username: Set(MAINTENANCE.into()),
        account_id: Set(manager.account_id),
        advertiser_account_id: Set(Some(advertiser.account_id)),
        action: Set(AuditAction::Update),
        context: Set("campaign".into()),
        context_id: Set(id),
        parent_id: Set(Some(advertiser.id)),
        details: Set(json!({ "name": campaign.name, "fields": fields })),
        ..Default::default()
    };
    entry.insert(&db).await?;
    db.commit().await
}
