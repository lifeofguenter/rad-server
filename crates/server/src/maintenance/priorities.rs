//! Sets how often each contract ad is shown in its zones until the next run, and updates the eCPM
//! that decides between remnant campaigns.
//!
//! Rules from Revive's `OA_Maintenance_Priority_AdServer` and its tasks. The calculations are in
//! `reoxide_core`; this collects their input and stores the result.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use chrono_tz::Tz;
use reoxide_core::allocation::{
    self, Allocation, Banner, Demand, WeekForecast, required_impressions, split_campaign,
};
use reoxide_core::compensation::{self, AdPriority, Past, ZoneAd};
use reoxide_core::ecpm::{DefaultRatios, Period, Totals, ecpm};
use reoxide_core::interval::OperationInterval;
use reoxide_entity::enums::{CampaignStatus, Rules};
use reoxide_entity::{
    ad_stat, advertiser, banner, banner_zone, campaign, priority_history, rule_set,
};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};

use super::campaigns::totals;
use crate::catalog::{self, Snapshot};
use crate::preferences::AllPreferences;
use crate::settings::Settings;
use crate::timezone::{first_moment, last_moment};

/// Contract levels for which managers can let eCPM decide when a zone is oversold.
pub const ECPM_LEVELS: std::ops::RangeInclusive<i16> = 6..=9;
const ROWS_PER_STATEMENT: usize = 2000;

type Pair = (i64, i64);

pub async fn update(
    db: &DatabaseConnection,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    let snapshot = catalog::load(db).await?;
    let preferences = AllPreferences::load(db).await?;
    let interval = settings.priority.interval();

    let demands = demands(db, settings, &snapshot, &preferences, now).await?;
    let traffic = recent_traffic(db, interval, now).await?;
    let default_forecast = settings.priority.default_forecast() as f64;
    let allocations = allocation::allocate(&demands, &traffic, default_forecast);
    let priorities = compensate(db, settings, &allocations, &traffic, now).await?;
    store(db, &priorities, interval.bounds(now).start, now).await?;
    update_ecpm(db, settings, now).await
}

/// What each banner of a contract campaign needs in the current interval.
async fn demands(
    db: &DatabaseConnection,
    settings: &Settings,
    snapshot: &Snapshot,
    preferences: &AllPreferences,
    now: DateTime<Utc>,
) -> Result<Vec<Demand>, DbErr> {
    let campaigns = campaign::Entity::find()
        .filter(campaign::Column::Status.eq(CampaignStatus::Running))
        .filter(campaign::Column::Priority.gte(1))
        .filter(
            Condition::any()
                .add(campaign::Column::EndsAt.is_null())
                .add(campaign::Column::EndsAt.gte(now)),
        )
        .order_by_asc(campaign::Column::Id)
        .find_also_related(advertiser::Entity)
        .all(db)
        .await?;

    let mut zones: HashMap<i64, Vec<i64>> = HashMap::new();
    for zone in snapshot.catalog.zones.values() {
        for candidate in zone.pool.iter() {
            zones.entry(candidate.ad.id).or_default().push(zone.id);
        }
    }
    zones.values_mut().for_each(|zones| zones.sort_unstable());
    let mut ads: HashMap<i64, Vec<&reoxide_core::model::Candidate>> = HashMap::new();
    for (_, candidate) in &snapshot.catalog.direct {
        ads.entry(candidate.ad.campaign_id).or_default().push(candidate);
    }

    let forecasts = week_forecasts(db, settings, snapshot, now).await?;
    let ids: Vec<i64> = campaigns.iter().map(|(campaign, _)| campaign.id).collect();
    let delivered = totals(db, &ids, Condition::all()).await?;
    let ratios = ratios(db, settings, &ids, now).await?;
    let mut demands = Vec::new();
    for (campaign, advertiser) in campaigns {
        let timezone = advertiser.map_or(Tz::UTC, |row| preferences.of(row.account_id).timezone);
        let delivered = delivered.get(&campaign.id).copied().unwrap_or_default();
        let target = |value: Option<i64>| value.unwrap_or(0).max(0);
        let lifetime = Totals {
            impressions: target(campaign.target_impressions),
            clicks: target(campaign.target_clicks),
            conversions: target(campaign.target_conversions),
        };
        let daily = Totals {
            impressions: target(campaign.daily_impressions),
            clicks: target(campaign.daily_clicks),
            conversions: target(campaign.daily_conversions),
        };
        let (targets, delivered, end) = match campaign.ends_at {
            Some(end) if lifetime != Totals::default() => (lifetime, delivered, end),
            end if daily != Totals::default() => {
                let (day_start, day_end) = local_day(now, timezone);
                let today = Condition::all()
                    .add(ad_stat::Column::IntervalStart.gte(day_start))
                    .add(ad_stat::Column::IntervalStart.lte(now));
                let today = totals(db, &[campaign.id], today).await?;
                let today = today.get(&campaign.id).copied().unwrap_or_default();
                (daily, today, end.map_or(day_end, |end| end.min(day_end)))
            }
            _ => continue,
        };
        let required = required_impressions(
            targets,
            delivered,
            ratios.get(&campaign.id).copied().unwrap_or_else(|| default_ratios(settings)),
            settings.priority.overdelivery_percent,
        );
        let candidates = ads.get(&campaign.id).map_or(&[][..], Vec::as_slice);
        let none = Vec::new();
        let banners: Vec<Banner> = candidates
            .iter()
            .map(|candidate| Banner {
                ad_id: candidate.ad.id,
                weight: candidate.odds.weight,
                targeting: &candidate.ad.targeting,
                zones: zones.get(&candidate.ad.id).unwrap_or(&none),
            })
            .collect();
        let interval = settings.priority.interval();
        let parts = split_campaign(required, end, &banners, &forecasts, interval, now);
        demands.extend(parts.into_iter().map(|(ad_id, required)| Demand {
            ad_id,
            level: u8::try_from(campaign.priority).unwrap_or(1),
            required,
            zones: zones.get(&ad_id).cloned().unwrap_or_default(),
        }));
    }
    Ok(demands)
}

/// Start and last second of today.
fn local_day(now: DateTime<Utc>, timezone: Tz) -> (DateTime<Utc>, DateTime<Utc>) {
    let today = now.with_timezone(&timezone).date_naive();
    (first_moment(today, timezone), last_moment(today, timezone))
}

fn default_ratios(settings: &Settings) -> DefaultRatios {
    DefaultRatios {
        click: settings.priority.default_click_ratio,
        conversion: settings.priority.default_conversion_ratio,
    }
}

/// Clicks and conversions per impression of campaigns that have delivered enough to tell.
async fn ratios(
    db: &impl ConnectionTrait,
    settings: &Settings,
    campaigns: &[i64],
    now: DateTime<Utc>,
) -> Result<HashMap<i64, DefaultRatios>, DbErr> {
    let since = now - Duration::days(settings.priority.ratio_days);
    let recent = Condition::all().add(ad_stat::Column::IntervalStart.gte(since));
    let defaults = default_ratios(settings);
    let recent = totals(db, campaigns, recent).await?.into_iter();
    Ok(recent
        .filter(|(_, totals)| totals.impressions >= settings.priority.ratio_impressions.max(1))
        .map(|(id, totals)| {
            let ratio = |events: i64, default: f64| {
                if events > 0 { events as f64 / totals.impressions as f64 } else { default }
            };
            let click = ratio(totals.clicks, defaults.click);
            let conversion = ratio(totals.conversions, defaults.conversion);
            (id, DefaultRatios { click, conversion })
        })
        .collect())
}

/// Impressions per zone and interval, including blank ones: they are room for ads too.
async fn zone_impressions(
    db: &impl ConnectionTrait,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
) -> Result<Vec<(i64, DateTime<Utc>, i64)>, DbErr> {
    use sea_orm::sea_query::ExprTrait;
    let sum = Expr::col(ad_stat::Column::Impressions).sum().cast_as("bigint");
    ad_stat::Entity::find()
        .select_only()
        .column(ad_stat::Column::ZoneId)
        .column(ad_stat::Column::IntervalStart)
        .expr_as(sum, "impressions")
        .filter(ad_stat::Column::IntervalStart.gte(from))
        .filter(ad_stat::Column::IntervalStart.lt(until))
        .group_by(ad_stat::Column::ZoneId)
        .group_by(ad_stat::Column::IntervalStart)
        .into_tuple()
        .all(db)
        .await
}

/// Average impressions per interval of each zone over the last hour. Zones without any are left
/// out.
async fn recent_traffic(
    db: &impl ConnectionTrait,
    interval: OperationInterval,
    now: DateTime<Utc>,
) -> Result<HashMap<i64, f64>, DbErr> {
    let start = interval.bounds(now).start;
    let mut sums: HashMap<i64, (i64, i64)> = HashMap::new();
    for (zone, _, impressions) in zone_impressions(db, start - Duration::hours(1), start).await? {
        let sum = sums.entry(zone).or_default();
        *sum = (sum.0 + impressions, sum.1 + 1);
    }
    let averages = sums.into_iter().map(|(zone, (sum, n))| (zone, (sum as f64 / n as f64).round()));
    Ok(averages.filter(|(_, average)| *average > 0.0).collect())
}

/// Expected impressions of each zone for every interval of a week, taken from the last one.
async fn week_forecasts(
    db: &impl ConnectionTrait,
    settings: &Settings,
    snapshot: &Snapshot,
    now: DateTime<Utc>,
) -> Result<HashMap<i64, WeekForecast>, DbErr> {
    let interval = settings.priority.interval();
    let start = interval.bounds(now).start;
    let mut known: HashMap<i64, HashMap<u32, f64>> = HashMap::new();
    for (zone, at, impressions) in zone_impressions(db, start - Duration::days(7), start).await? {
        known.entry(zone).or_default().insert(interval.id(at), impressions as f64);
    }
    let default = settings.priority.default_forecast() as f64;
    let current = interval.id(now);
    let none = HashMap::new();
    let forecast = |zone: &i64| {
        let known = known.get(zone).unwrap_or(&none);
        let average = known.values().sum::<f64>() / (known.len().max(1) as f64);
        let filler = Some(average.floor()).filter(|average| *average > 0.0).unwrap_or(default);
        let value = |id: u32| known.get(&id).copied().unwrap_or(filler);
        let mut week: WeekForecast = (0..interval.per_week()).map(value).collect();
        // The last interval says more about this one than the same time a week ago.
        week[current as usize] = value(interval.previous_id(current));
        (*zone, week)
    };
    Ok(snapshot.catalog.zones.keys().map(forecast).collect())
}

async fn compensate(
    db: &impl ConnectionTrait,
    settings: &Settings,
    allocations: &[Allocation],
    traffic: &HashMap<i64, f64>,
    now: DateTime<Utc>,
) -> Result<Vec<AdPriority>, DbErr> {
    let pairs: HashSet<Pair> = allocations.iter().map(|a| (a.ad_id, a.zone_id)).collect();
    let past = past(db, settings.priority.interval(), &pairs, now).await?;
    let changed = changed_targeting(db).await?;
    let mut zones: HashMap<i64, compensation::Zone> = HashMap::new();
    for allocation in allocations {
        let zone = zones.entry(allocation.zone_id).or_insert_with(|| {
            let recent = traffic.get(&allocation.zone_id).copied();
            compensation::Zone {
                id: allocation.zone_id,
                available: recent.unwrap_or_else(|| settings.priority.idle_forecast()),
                active: recent.is_some(),
                ads: Vec::new(),
            }
        });
        let pair = (allocation.ad_id, allocation.zone_id);
        zone.ads.push(ZoneAd {
            ad_id: allocation.ad_id,
            required: allocation.required,
            requested: allocation.requested,
            to_be_delivered: allocation.to_be_delivered,
            targeting_changed: changed.contains(&allocation.ad_id),
            past: past.get(&pair).copied().unwrap_or_default(),
        });
    }
    Ok(zones.values().flat_map(compensation::priorities).collect())
}

/// Ads whose delivery rules, or the sets these refer to, are newer than the last complete run.
async fn changed_targeting(db: &impl ConnectionTrait) -> Result<HashSet<i64>, DbErr> {
    let Some(last) = super::last_started(db).await? else { return Ok(HashSet::new()) };
    let ids = banner::Entity::find()
        .select_only()
        .column(banner::Column::Id)
        .filter(banner::Column::RulesChangedAt.gte(last))
        .into_tuple::<i64>()
        .all(db)
        .await?;
    let mut changed: HashSet<i64> = ids.into_iter().collect();
    let sets: HashSet<i64> = rule_set::Entity::find()
        .select_only()
        .column(rule_set::Column::Id)
        .filter(rule_set::Column::RulesChangedAt.gte(last))
        .into_tuple::<i64>()
        .all(db)
        .await?
        .into_iter()
        .collect();
    if !sets.is_empty() {
        let banners: Vec<(i64, Rules)> = banner::Entity::find()
            .select_only()
            .columns([banner::Column::Id, banner::Column::Rules])
            .filter(banner::Column::RulesChangedAt.is_not_null())
            .into_tuple()
            .all(db)
            .await?;
        let refers = |rules: &Rules| {
            rules.0.iter().flat_map(|rule| rule.rule_sets()).any(|id| sets.contains(id))
        };
        changed.extend(banners.iter().filter(|(_, rules)| refers(rules)).map(|(id, _)| id));
    }
    Ok(changed)
}

/// What was asked of each ad in each zone, and what came of it, in the last interval that has a
/// record for the pair within a week.
async fn past(
    db: &impl ConnectionTrait,
    interval: OperationInterval,
    pairs: &HashSet<Pair>,
    now: DateTime<Utc>,
) -> Result<HashMap<Pair, Past>, DbErr> {
    let start = interval.bounds(now).start;
    let last = interval.previous_bounds(now).start;
    let newest = sea_orm::sea_query::Func::max(Expr::col(priority_history::Column::IntervalStart));
    let recorded: Vec<(i64, i64, DateTime<Utc>)> = priority_history::Entity::find()
        .select_only()
        .column(priority_history::Column::BannerId)
        .column(priority_history::Column::ZoneId)
        .expr_as(newest, "recorded")
        .filter(priority_history::Column::IntervalStart.gte(start - Duration::days(7)))
        .filter(priority_history::Column::IntervalStart.lt(start))
        .filter(priority_history::Column::ZoneId.ne(0))
        .group_by(priority_history::Column::BannerId)
        .group_by(priority_history::Column::ZoneId)
        .into_tuple()
        .all(db)
        .await?;
    let mut by_interval: HashMap<DateTime<Utc>, HashSet<Pair>> = HashMap::new();
    for (ad, zone, recorded) in recorded {
        if pairs.contains(&(ad, zone)) {
            by_interval.entry(recorded).or_default().insert((ad, zone));
        }
    }
    let delivered_last = delivered(db, last).await?;
    let mut past = HashMap::new();
    for (recorded, pairs) in by_interval {
        let delivered_then =
            if recorded == last { delivered_last.clone() } else { delivered(db, recorded).await? };
        let rows = priority_history::Entity::find()
            .filter(priority_history::Column::IntervalStart.eq(recorded))
            .filter(priority_history::Column::ZoneId.ne(0))
            .all(db)
            .await?;
        let mut grouped: HashMap<Pair, Vec<priority_history::Model>> = HashMap::new();
        for row in rows {
            let pair = (row.banner_id, row.zone_id);
            if pairs.contains(&pair) {
                grouped.entry(pair).or_default().push(row);
            }
        }
        let end = recorded + Duration::seconds(interval.seconds());
        for (pair, rows) in grouped {
            let delivered = delivered_last.get(&pair).or_else(|| delivered_then.get(&pair));
            let average = average(&rows, recorded, end);
            past.insert(pair, Past { delivered: delivered.copied(), ..average });
        }
    }
    Ok(past)
}

async fn delivered(
    db: &impl ConnectionTrait,
    start: DateTime<Utc>,
) -> Result<HashMap<Pair, f64>, DbErr> {
    use sea_orm::sea_query::ExprTrait;
    let sum = Expr::col(ad_stat::Column::Impressions).sum().cast_as("bigint");
    let rows: Vec<(i64, i64, i64)> = ad_stat::Entity::find()
        .select_only()
        .column(ad_stat::Column::BannerId)
        .column(ad_stat::Column::ZoneId)
        .expr_as(sum, "impressions")
        .filter(ad_stat::Column::IntervalStart.eq(start))
        .filter(ad_stat::Column::Impressions.gt(0))
        .group_by(ad_stat::Column::BannerId)
        .group_by(ad_stat::Column::ZoneId)
        .into_tuple()
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|(ad, zone, n)| ((ad, zone), n as f64)).collect())
}

/// Priorities can change within an interval, when maintenance is run by hand. Each record then
/// counts for as long as it was in use.
fn average(rows: &[priority_history::Model], start: DateTime<Utc>, end: DateTime<Utc>) -> Past {
    let seconds = |row: &priority_history::Model| {
        let until = row.expired_at.unwrap_or(end).min(end);
        (until - row.created_at.max(start)).num_seconds().max(0) as f64
    };
    let total: f64 = rows.iter().map(seconds).sum();
    let mean = |value: fn(&priority_history::Model) -> f64| {
        if total > 0.0 {
            rows.iter().map(|row| value(row) * seconds(row)).sum::<f64>() / total
        } else {
            rows.last().map_or(0.0, value)
        }
    };
    let latest = rows.iter().max_by_key(|row| row.created_at);
    Past {
        requested: Some(mean(|row| row.requested)),
        delivered: None,
        to_be_delivered: latest.map(|row| row.to_be_delivered),
        factor: Some(mean(|row| row.factor)),
        traffic_fraction: latest
            .filter(|row| row.traffic_fraction.is_some())
            .map(|_| mean(|row| row.traffic_fraction.unwrap_or(0.0))),
    }
}

async fn store(
    db: &DatabaseConnection,
    priorities: &[AdPriority],
    interval_start: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    let by_pair: HashMap<Pair, &AdPriority> =
        priorities.iter().map(|priority| ((priority.ad_id, priority.zone_id), priority)).collect();
    let db = db.begin().await?;

    // Locked, so that a link that is removed right now is not created again below.
    let links = banner_zone::Entity::find()
        .order_by_asc(banner_zone::Column::BannerId)
        .order_by_asc(banner_zone::Column::ZoneId)
        .lock_exclusive()
        .all(&db)
        .await?;
    let changed: Vec<banner_zone::Model> = links
        .into_iter()
        .filter_map(|link| {
            let new = by_pair.get(&(link.banner_id, link.zone_id));
            let updated = banner_zone::Model {
                priority: new.map_or(0.0, |new| new.priority),
                priority_factor: new.map_or(1.0, |new| new.factor),
                to_be_delivered: new.is_none_or(|new| new.to_be_delivered),
                ..link.clone()
            };
            (updated != link).then_some(updated)
        })
        .collect();
    for rows in changed.chunks(ROWS_PER_STATEMENT) {
        use banner_zone::Column::{BannerId, Priority, PriorityFactor, ToBeDelivered, ZoneId};
        let update = OnConflict::columns([BannerId, ZoneId])
            .update_columns([Priority, PriorityFactor, ToBeDelivered])
            .to_owned();
        let rows = rows.iter().cloned().map(sea_orm::IntoActiveModel::into_active_model);
        // Only the key and the changed columns matter; the rows exist already.
        banner_zone::Entity::insert_many(rows.map(mark_set))
            .on_conflict(update)
            .exec_without_returning(&db)
            .await?;
    }

    let direct: HashMap<i64, f64> =
        by_pair.iter().filter(|(pair, _)| pair.1 == 0).map(|(p, v)| (p.0, v.priority)).collect();
    banner::Entity::update_many()
        .col_expr(banner::Column::DirectPriority, Expr::value(0.0))
        .filter(banner::Column::DirectPriority.ne(0.0))
        .filter(banner::Column::Id.is_not_in(direct.keys().copied()))
        .exec(&db)
        .await?;
    for (ad_id, priority) in direct {
        banner::Entity::update_many()
            .col_expr(banner::Column::DirectPriority, Expr::value(priority))
            .filter(banner::Column::Id.eq(ad_id))
            .filter(banner::Column::DirectPriority.ne(priority))
            .exec(&db)
            .await?;
    }

    priority_history::Entity::update_many()
        .col_expr(priority_history::Column::ExpiredAt, Expr::value(now))
        .filter(priority_history::Column::ExpiredAt.is_null())
        .exec(&db)
        .await?;
    for rows in priorities.chunks(ROWS_PER_STATEMENT) {
        let rows = rows.iter().map(|priority| priority_history::ActiveModel {
            interval_start: Set(interval_start),
            banner_id: Set(priority.ad_id),
            zone_id: Set(priority.zone_id),
            required: Set(priority.required),
            requested: Set(priority.requested),
            to_be_delivered: Set(priority.to_be_delivered),
            priority: Set(priority.priority),
            factor: Set(priority.factor),
            factor_limited: Set(priority.factor_limited),
            traffic_fraction: Set(priority.traffic_fraction),
            created_at: Set(now),
            ..Default::default()
        });
        priority_history::Entity::insert_many(rows).exec_without_returning(&db).await?;
    }
    db.commit().await
}

fn mark_set(row: banner_zone::ActiveModel) -> banner_zone::ActiveModel {
    use sea_orm::ActiveModelTrait;
    row.reset_all()
}

/// eCPM of the campaigns that compete on it: remnant ones, and the contract levels that share
/// what is oversold by it. As in Revive's `ECPMforContract`, these always have one. The preference
/// of the manager only decides whether they need a price to run.
async fn update_ecpm(
    db: &DatabaseConnection,
    settings: &Settings,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    let campaigns = campaign::Entity::find()
        .filter(campaign::Column::Status.eq(CampaignStatus::Running))
        .filter(
            Condition::any()
                .add(campaign::Column::Priority.eq(-2))
                .add(campaign::Column::Priority.is_in(ECPM_LEVELS)),
        )
        .all(db)
        .await?;
    let ids: Vec<i64> = campaigns.iter().map(|campaign| campaign.id).collect();
    let totals = totals(db, &ids, Condition::all()).await?;
    for campaign in campaigns {
        let value = match (campaign.revenue_type, campaign.revenue) {
            (Some(revenue_type), Some(revenue)) => ecpm(
                revenue_type.into(),
                revenue.try_into().unwrap_or(0.0),
                totals.get(&campaign.id).copied().unwrap_or_default(),
                Period { start: campaign.starts_at, end: campaign.ends_at },
                now,
                default_ratios(settings),
            ),
            _ => 0.0,
        };
        if value != campaign.ecpm {
            campaign::Entity::update_many()
                .col_expr(campaign::Column::Ecpm, Expr::value(value))
                .filter(campaign::Column::Id.eq(campaign.id))
                .exec(db)
                .await?;
        }
    }
    Ok(())
}
