//! Requests, impressions, clicks, conversions and revenue, over time or by object.
//!
//! Rules from Revive's `OA_Admin_Statistics`: days are those of the account's time zone, and only
//! what ads did counts. Requests without an ad are not part of the statistics.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Datelike, Duration, Months, NaiveDate, Utc};
use chrono_tz::Tz;
use reoxide_entity::enums::{ConversionAction, ConversionStatus};
use reoxide_entity::{
    ad_stat, advertiser, banner, campaign, conversion, manager, video_stat, website, zone,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use sea_orm::sea_query::{Alias, Expr, ExprTrait, Func, SimpleExpr};
use sea_orm::{
    ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, JoinType, QueryFilter, QueryOrder,
    QuerySelect, RelationDef, RelationTrait, Select,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::access::{Actor, Scope};
use super::error::Error;
use super::links::hidden;
use super::sheets::{self, Cell, Sheet, Table};
use crate::app::App;
use crate::preferences::{Preferences, StatisticsColumn};
use crate::settings::Settings;
use crate::timezone::first_moment;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/statistics", get(show))
        .route("/statistics/export", get(export))
        .route("/statistics/video", get(video))
        .route("/statistics/video/export", get(video_export))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Breakdown {
    Hour,
    Day,
    Week,
    Month,
    Weekday,
    Manager,
    Advertiser,
    Campaign,
    Banner,
    Website,
    Zone,
}

impl Breakdown {
    fn is_time(self) -> bool {
        use Breakdown::*;
        matches!(self, Hour | Day | Week | Month | Weekday)
    }

    fn is_inventory(self) -> bool {
        matches!(self, Self::Website | Self::Zone)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::Weekday => "Day of week",
            Self::Manager => "Manager",
            Self::Advertiser => "Advertiser",
            Self::Campaign => "Campaign",
            Self::Banner => "Banner",
            Self::Website => "Website",
            Self::Zone => "Zone",
        }
    }
}

/// Which statistics are wanted. Everything that is not set is not restricted.
#[derive(Debug, Clone, Deserialize, TS)]
#[ts(export, optional_fields)]
pub struct StatisticsQuery {
    pub by: Breakdown,
    /// First and last day. Without them, everything there is.
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub manager: Option<i64>,
    pub advertiser: Option<i64>,
    pub campaign: Option<i64>,
    pub banner: Option<i64>,
    pub website: Option<i64>,
    pub zone: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[ts(export)]
pub struct Figures {
    pub requests: i64,
    pub impressions: i64,
    pub clicks: i64,
    pub ctr: f64,
    pub conversions: i64,
    pub pending_conversions: i64,
    /// Conversions after a view per impression, and after a click per click.
    pub impression_sr: f64,
    pub click_sr: f64,
    pub revenue: f64,
    pub basket_value: f64,
    pub items: i64,
    pub ecpm: f64,
    pub ecpc: f64,
    pub ecps: f64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct StatisticsRow {
    /// Start of the period, or the id of the object.
    pub key: String,
    pub name: String,
    #[serde(flatten)]
    pub figures: Figures,
}

/// An object the statistics are restricted to.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct Crumb {
    pub kind: Breakdown,
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Statistics {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub path: Vec<Crumb>,
    pub columns: Vec<StatisticsColumn>,
    pub rows: Vec<StatisticsRow>,
    pub total: Figures,
}

/// Sums that can be added up, unlike ratios.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Counts {
    pub requests: i64,
    pub impressions: i64,
    pub clicks: i64,
    pub conversions: i64,
    pub pending: i64,
    pub after_view: i64,
    pub after_click: i64,
    pub revenue: Decimal,
    pub basket_value: Decimal,
    pub items: i64,
}

impl std::ops::AddAssign for Counts {
    fn add_assign(&mut self, other: Self) {
        self.requests += other.requests;
        self.impressions += other.impressions;
        self.clicks += other.clicks;
        self.conversions += other.conversions;
        self.pending += other.pending;
        self.after_view += other.after_view;
        self.after_click += other.after_click;
        self.revenue += other.revenue;
        self.basket_value += other.basket_value;
        self.items += other.items;
    }
}

impl std::iter::Sum for Counts {
    fn sum<I: Iterator<Item = Self>>(counts: I) -> Self {
        counts.fold(Self::default(), |mut total, counts| {
            total += counts;
            total
        })
    }
}

impl Counts {
    pub fn figures(&self) -> Figures {
        let per = |value: f64, count: i64| if count > 0 { value / count as f64 } else { 0.0 };
        let revenue = self.revenue.to_f64().unwrap_or_default();
        Figures {
            requests: self.requests,
            impressions: self.impressions,
            clicks: self.clicks,
            ctr: per(self.clicks as f64, self.impressions),
            conversions: self.conversions,
            pending_conversions: self.pending,
            impression_sr: per(self.after_view as f64, self.impressions),
            click_sr: per(self.after_click as f64, self.clicks),
            revenue,
            basket_value: self.basket_value.to_f64().unwrap_or_default(),
            items: self.items,
            ecpm: per(revenue * 1000.0, self.impressions),
            ecpc: per(revenue, self.clicks),
            ecps: per(revenue, self.conversions),
        }
    }
}

/// Everything events belong to: the campaign they were counted for with its advertiser, their
/// banner if it still exists, and their zone with its website, unless the ad was requested without
/// a zone.
pub fn facts<E: EntityTrait>(
    campaign_id: E::Column,
    banner_id: E::Column,
    zone_id: E::Column,
) -> Select<E> {
    let campaign: RelationDef =
        E::belongs_to(campaign::Entity).from(campaign_id).to(campaign::Column::Id).into();
    let banner: RelationDef =
        E::belongs_to(banner::Entity).from(banner_id).to(banner::Column::Id).into();
    let zone: RelationDef = E::belongs_to(zone::Entity).from(zone_id).to(zone::Column::Id).into();
    E::find()
        .join(JoinType::InnerJoin, campaign)
        .join(JoinType::InnerJoin, campaign::Relation::Advertiser.def())
        .join(JoinType::LeftJoin, banner)
        .join(JoinType::LeftJoin, zone)
        .join(JoinType::LeftJoin, zone::Relation::Website.def())
}

/// What an actor may see, narrowed down to what was asked for.
pub struct Selection {
    pub condition: Condition,
    pub path: Vec<Crumb>,
}

impl Selection {
    pub async fn of(app: &App, actor: &Actor, query: &StatisticsQuery) -> Result<Self, Error> {
        let mut selection = Self { condition: Condition::all(), path: Vec::new() };
        let restrict = |selection: &mut Self, column: SimpleExpr| {
            selection.condition = selection.condition.clone().add(column);
        };
        restrict(
            &mut selection,
            match actor.scope {
                Scope::Admin => match query.manager {
                    Some(id) => advertiser::Column::ManagerId.eq(id),
                    None => Expr::val(true),
                },
                Scope::Manager { id } => advertiser::Column::ManagerId.eq(id),
                Scope::Advertiser { id, .. } => advertiser::Column::Id.eq(id),
                Scope::Website { id, .. } => website::Column::Id.eq(id),
            },
        );
        let objects = [
            (Breakdown::Manager, query.manager),
            (Breakdown::Advertiser, query.advertiser),
            (Breakdown::Campaign, query.campaign),
            (Breakdown::Banner, query.banner),
            (Breakdown::Website, query.website),
            (Breakdown::Zone, query.zone),
        ];
        for (kind, id) in objects {
            let Some(id) = id else { continue };
            let name = selection.name_of(app, actor, kind, id).await?;
            selection.path.push(Crumb { kind, id, name });
            if kind != Breakdown::Manager {
                restrict(&mut selection, id_column(kind).eq(id));
            }
        }
        Ok(selection)
    }

    /// The name of an object the actor may see statistics of. What belongs to the other side, such
    /// as the websites an advertiser's ads were shown on, is only known if there are any.
    async fn name_of(
        &self,
        app: &App,
        actor: &Actor,
        kind: Breakdown,
        id: i64,
    ) -> Result<String, Error> {
        let db = &app.db;
        if kind == Breakdown::Manager {
            actor.admin()?;
            let row = manager::Entity::find_by_id(id).one(db).await?;
            return Ok(row.ok_or(Error::NotFound)?.name);
        }
        // Administrators have to switch to the manager to see more.
        if actor.scope == Scope::Admin {
            return Err(Error::Forbidden);
        }
        let is_foreign = match actor.scope {
            Scope::Advertiser { .. } => kind.is_inventory(),
            Scope::Website { .. } => !kind.is_inventory(),
            _ => false,
        };
        if is_foreign {
            let condition = self.condition.clone().add(id_column(kind).eq(id));
            let names = names(db, actor, kind, condition).await?;
            return names.into_values().next().ok_or(Error::NotFound);
        }
        Ok(match kind {
            Breakdown::Advertiser => actor.advertiser(db, id).await?.row.name,
            Breakdown::Campaign => actor.campaign(db, id).await?.row.name,
            Breakdown::Banner => actor.banner(db, id).await?.row.name,
            Breakdown::Website => actor.website(db, id).await?.row.name,
            _ => actor.zone(db, id).await?.row.name,
        })
    }
}

fn id_column(kind: Breakdown) -> Expr {
    match kind {
        Breakdown::Advertiser => Expr::col((advertiser::Entity, advertiser::Column::Id)),
        Breakdown::Campaign => Expr::col((campaign::Entity, campaign::Column::Id)),
        Breakdown::Banner => Expr::col((banner::Entity, banner::Column::Id)),
        Breakdown::Website => Expr::col((website::Entity, website::Column::Id)),
        Breakdown::Zone => Expr::col((zone::Entity, zone::Column::Id)),
        _ => Expr::col((advertiser::Entity, advertiser::Column::ManagerId)),
    }
}

/// What is needed to hide the names of anonymous campaigns and of the websites they were on.
type NameRow = (Option<i64>, Option<String>, bool);

/// Names of the objects that have any statistics under this condition.
async fn names(
    db: &impl ConnectionTrait,
    actor: &Actor,
    kind: Breakdown,
    condition: Condition,
) -> Result<HashMap<i64, String>, DbErr> {
    let name = match kind {
        Breakdown::Advertiser => Expr::col((advertiser::Entity, advertiser::Column::Name)),
        Breakdown::Campaign => Expr::col((campaign::Entity, campaign::Column::Name)),
        Breakdown::Banner => Expr::col((banner::Entity, banner::Column::Name)),
        Breakdown::Website => Expr::col((website::Entity, website::Column::Name)),
        _ => Expr::col((zone::Entity, zone::Column::Name)),
    };
    let rows: Vec<NameRow> = facts::<ad_stat::Entity>(
        ad_stat::Column::CampaignId,
        ad_stat::Column::BannerId,
        ad_stat::Column::ZoneId,
    )
    .select_only()
    .expr_as(id_column(kind), "object_id")
    .expr_as(name, "object_name")
    .expr_as(
        Expr::expr(Func::cust("bool_or").arg(campaign::Column::Anonymous.into_expr())),
        "is_anonymous",
    )
    .filter(condition)
    .group_by(Expr::col(Alias::new("object_id")))
    .group_by(Expr::col(Alias::new("object_name")))
    .into_tuple()
    .all(db)
    .await?;
    let what = kind.name().to_lowercase();
    Ok(rows
        .into_iter()
        .filter_map(|(id, name, is_anonymous)| {
            let (id, name) = (id?, name?);
            Some((id, hidden(actor, is_anonymous, &what, id).unwrap_or(name)))
        })
        .collect())
}

/// Name of the grouped expression. Postgres takes a name in GROUP BY for a column if there is one,
/// and conversions have a column `key`.
const KEY: &str = "group_key";

/// Keys of ads that were chosen directly, and of banners and zones that have been deleted.
const DIRECT: i64 = 0;
const DELETED: i64 = -1;

/// The key events are grouped by. Weeks are put together from days.
pub fn key_of(by: Breakdown, time: SimpleExpr, zone_id: SimpleExpr, timezone: Tz) -> SimpleExpr {
    let format = match by {
        Breakdown::Hour => "HH24",
        Breakdown::Day | Breakdown::Week => "YYYY-MM-DD",
        Breakdown::Month => "YYYY-MM",
        // Sunday is 1.
        Breakdown::Weekday => "D",
        by if by.is_inventory() => {
            let gone = Expr::case(zone_id.eq(DIRECT), Expr::val(DIRECT)).finally(DELETED);
            return Expr::expr(Func::coalesce([id_column(by), gone.into()])).cast_as("text");
        }
        Breakdown::Banner => {
            let id = Func::coalesce([id_column(by), Expr::val(DELETED)]);
            return Expr::expr(id).cast_as("text");
        }
        _ => return id_column(by).cast_as("text"),
    };
    let local = Func::cust("timezone").arg(timezone.name()).arg(time);
    Expr::expr(Func::cust("to_char").arg(local).arg(format))
}

/// Postgres adds up whole numbers as decimals. This keeps them whole.
fn sum(column: impl ColumnTrait) -> SimpleExpr {
    column.sum().cast_as("bigint")
}

/// Adds up everything in a period, by key.
pub async fn counts(
    db: &impl ConnectionTrait,
    by: Breakdown,
    condition: &Condition,
    period: &Period,
) -> Result<BTreeMap<String, Counts>, DbErr> {
    let key = Expr::col(Alias::new(KEY));
    let start = Expr::col((ad_stat::Entity, ad_stat::Column::IntervalStart));
    let zone = Expr::col((ad_stat::Entity, ad_stat::Column::ZoneId));
    type Row = (String, i64, i64, i64, i64, Decimal, Decimal, i64);
    let rows: Vec<Row> = facts::<ad_stat::Entity>(
        ad_stat::Column::CampaignId,
        ad_stat::Column::BannerId,
        ad_stat::Column::ZoneId,
    )
    .select_only()
    .expr_as(key_of(by, start, zone, period.timezone), KEY)
    .expr_as(sum(ad_stat::Column::Requests), "requests")
    .expr_as(sum(ad_stat::Column::Impressions), "impressions")
    .expr_as(sum(ad_stat::Column::Clicks), "clicks")
    .expr_as(sum(ad_stat::Column::Conversions), "conversions")
    .expr_as(ad_stat::Column::Revenue.sum(), "revenue")
    .expr_as(ad_stat::Column::BasketValue.sum(), "basket_value")
    .expr_as(sum(ad_stat::Column::Items), "items")
    .filter(condition.clone())
    .filter(ad_stat::Column::IntervalStart.gte(period.start()))
    .filter(ad_stat::Column::IntervalStart.lt(period.end()))
    .group_by(key.clone())
    .into_tuple()
    .all(db)
    .await?;
    let mut counts = BTreeMap::new();
    for row in rows {
        let (key, requests, impressions, clicks, conversions, revenue, basket_value, items) = row;
        counts.insert(
            key,
            Counts {
                requests,
                impressions,
                clicks,
                conversions,
                revenue,
                basket_value,
                items,
                ..Counts::default()
            },
        );
    }

    // A conversion is counted in the interval it falls in, as the rest of the row. Its start can be
    // on another day than the conversion where a timezone is half an hour off.
    let minutes = Settings::load(db).await?.priority.interval().minutes();
    let time: SimpleExpr = Func::cust("date_bin")
        .arg(Expr::val(format!("{minutes} minutes")).cast_as("interval"))
        .arg(Expr::col((conversion::Entity, conversion::Column::ConvertedAt)))
        .arg(Expr::val("2000-01-01T00:00:00Z").cast_as("timestamptz"))
        .into();
    let zone = Expr::col((conversion::Entity, conversion::Column::ZoneId));
    type Conversions = (String, ConversionStatus, ConversionAction, i64);
    let rows: Vec<Conversions> = facts::<conversion::Entity>(
        conversion::Column::CampaignId,
        conversion::Column::BannerId,
        conversion::Column::ZoneId,
    )
    .select_only()
    .expr_as(key_of(by, time.clone(), zone, period.timezone), KEY)
    .column(conversion::Column::Status)
    .column(conversion::Column::Action)
    .expr_as(conversion::Column::Id.count(), "conversions")
    .filter(condition.clone())
    .filter(time.clone().gte(period.start()))
    .filter(time.lt(period.end()))
    .filter(
        Condition::any()
            .add(conversion::Column::Status.eq(ConversionStatus::Pending))
            .add(conversion::Column::Counted.eq(true)),
    )
    .group_by(key)
    .group_by(conversion::Column::Status)
    .group_by(conversion::Column::Action)
    .into_tuple()
    .all(db)
    .await?;
    for (key, status, action, number) in rows {
        let counts = counts.entry(key).or_default();
        match (status, action) {
            (ConversionStatus::Pending, _) => counts.pending += number,
            (_, ConversionAction::View) => counts.after_view += number,
            (_, ConversionAction::Click) => counts.after_click += number,
        }
    }
    Ok(counts)
}

/// Whole days of a time zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Period {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub timezone: Tz,
}

impl Period {
    pub fn start(&self) -> DateTime<Utc> {
        first_moment(self.from, self.timezone)
    }

    /// The first moment after it.
    pub fn end(&self) -> DateTime<Utc> {
        first_moment(self.to + Duration::days(1), self.timezone)
    }

    /// Nothing happens in the future, and without a start it begins with the first event.
    pub async fn resolve(
        db: &impl ConnectionTrait,
        condition: &Condition,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
        timezone: Tz,
    ) -> Result<Self, Error> {
        let local = |time: DateTime<Utc>| time.with_timezone(&timezone).date_naive();
        let today = local(Utc::now());
        let to = Ord::min(to.unwrap_or(today), today);
        let from = match from {
            Some(from) => from,
            None => {
                let first: Option<Option<DateTime<Utc>>> = facts::<ad_stat::Entity>(
                    ad_stat::Column::CampaignId,
                    ad_stat::Column::BannerId,
                    ad_stat::Column::ZoneId,
                )
                .select_only()
                .expr_as(ad_stat::Column::IntervalStart.min(), "first")
                .filter(condition.clone())
                .into_tuple()
                .one(db)
                .await?;
                first.flatten().map_or(to, local)
            }
        };
        if from.year() < 1970 {
            return Err(Error::field("from", "Invalid date"));
        }
        Ok(Self { from: Ord::min(from, to), to, timezone })
    }

    fn days(&self) -> impl Iterator<Item = NaiveDate> + use<> {
        let to = self.to;
        self.from.iter_days().take_while(move |day| *day <= to)
    }
}

const WEEKDAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// First day of the week a day is in.
fn week_of(day: NaiveDate, week_start: u8) -> NaiveDate {
    let since = (day.weekday().num_days_from_sunday() + 7 - u32::from(week_start % 7)) % 7;
    day - Duration::days(since.into())
}

/// A row for every part of the period, whether anything happened or not.
fn timeline(
    by: Breakdown,
    period: &Period,
    week_start: u8,
    mut counts: BTreeMap<String, Counts>,
) -> Vec<(String, String, Counts)> {
    let mut take = |key: String, name: String| {
        let counts = counts.remove(&key).unwrap_or_default();
        (key, name, counts)
    };
    match by {
        Breakdown::Hour => (0..24)
            .map(|hour| take(format!("{hour:02}"), format!("{hour:02}:00 - {hour:02}:59")))
            .collect(),
        Breakdown::Weekday => (0..7)
            .map(|day| usize::from((day + week_start) % 7))
            .map(|day| take((day + 1).to_string(), WEEKDAYS[day].to_owned()))
            .collect(),
        Breakdown::Month => {
            let first = period.from.with_day(1).expect("every month has a first day");
            (0..)
                .map_while(|months| first.checked_add_months(Months::new(months)))
                .take_while(|month| *month <= period.to)
                .map(|month| month.format("%Y-%m").to_string())
                .map(|month| take(month.clone(), month))
                .collect()
        }
        Breakdown::Week => {
            let mut weeks: Vec<(String, String, Counts)> = Vec::new();
            for day in period.days() {
                let (_, _, counts) = take(day.to_string(), String::new());
                let week = week_of(day, week_start).to_string();
                match weeks.last_mut() {
                    Some((key, _, total)) if *key == week => *total += counts,
                    _ => weeks.push((week.clone(), week, counts)),
                }
            }
            weeks
        }
        _ => period.days().map(|day| take(day.to_string(), day.to_string())).collect(),
    }
}

/// Everything the actor has of a kind, under what was asked for.
async fn inventory(
    db: &impl ConnectionTrait,
    actor: &Actor,
    query: &StatisticsQuery,
) -> Result<Option<HashMap<i64, String>>, DbErr> {
    let is_ads = query.advertiser.or(query.campaign).or(query.banner).is_some();
    let is_space = query.website.or(query.zone).is_some();
    let rows: Vec<(i64, String)> = match (query.by, actor.scope) {
        (Breakdown::Manager, _) => {
            manager::Entity::find()
                .select_only()
                .columns([manager::Column::Id, manager::Column::Name])
                .into_tuple()
                .all(db)
                .await?
        }
        // Where ads and space meet, only what has met counts.
        (by, _) if by.is_inventory() && is_ads => return Ok(None),
        (by, _) if !by.is_inventory() && is_space => return Ok(None),
        (by, scope) if by.is_inventory() => {
            let mut filter = Condition::all();
            filter = match scope {
                Scope::Website { id, .. } => filter.add(website::Column::Id.eq(id)),
                Scope::Manager { id } => filter.add(website::Column::ManagerId.eq(id)),
                // Advertisers have no space of their own, and admins see it by manager.
                Scope::Advertiser { .. } | Scope::Admin => return Ok(None),
            };
            filter = filter
                .add_option(query.website.map(|id| website::Column::Id.eq(id)))
                .add_option(query.zone.map(|id| zone::Column::Id.eq(id)));
            if by == Breakdown::Website {
                website::Entity::find()
                    .select_only()
                    .columns([website::Column::Id, website::Column::Name])
                    .filter(filter)
                    .into_tuple()
                    .all(db)
                    .await?
            } else {
                zone::Entity::find()
                    .select_only()
                    .columns([zone::Column::Id, zone::Column::Name])
                    .inner_join(website::Entity)
                    .filter(filter)
                    .into_tuple()
                    .all(db)
                    .await?
            }
        }
        (by, scope) => {
            let mut filter = Condition::all();
            filter = match scope {
                Scope::Advertiser { id, .. } => filter.add(advertiser::Column::Id.eq(id)),
                Scope::Manager { id } => filter.add(advertiser::Column::ManagerId.eq(id)),
                // Websites have no ads of their own, and admins see them by manager.
                Scope::Website { .. } | Scope::Admin => return Ok(None),
            };
            filter = filter
                .add_option(query.advertiser.map(|id| advertiser::Column::Id.eq(id)))
                .add_option(query.campaign.map(|id| campaign::Column::Id.eq(id)))
                .add_option(query.banner.map(|id| banner::Column::Id.eq(id)));
            match by {
                Breakdown::Advertiser => {
                    advertiser::Entity::find()
                        .select_only()
                        .columns([advertiser::Column::Id, advertiser::Column::Name])
                        .filter(filter)
                        .into_tuple()
                        .all(db)
                        .await?
                }
                Breakdown::Campaign => {
                    campaign::Entity::find()
                        .select_only()
                        .columns([campaign::Column::Id, campaign::Column::Name])
                        .inner_join(advertiser::Entity)
                        .filter(filter)
                        .into_tuple()
                        .all(db)
                        .await?
                }
                _ => {
                    banner::Entity::find()
                        .select_only()
                        .columns([banner::Column::Id, banner::Column::Name])
                        .inner_join(campaign::Entity)
                        .join(JoinType::InnerJoin, campaign::Relation::Advertiser.def())
                        .filter(filter)
                        .into_tuple()
                        .all(db)
                        .await?
                }
            }
        }
    };
    Ok(Some(rows.into_iter().collect()))
}

/// Columns that make sense with the current settings, in the order the account prefers.
pub fn columns(app: &App, preferences: &Preferences) -> Vec<StatisticsColumn> {
    let logging = &app.snapshot.load().settings.logging;
    let is_offered = |column: &StatisticsColumn| {
        (logging.conversions || !column.needs_conversions())
            && (logging.requests || *column != StatisticsColumn::Requests)
    };
    preferences.statistics_columns.iter().copied().filter(is_offered).collect()
}

pub async fn collect(
    app: &App,
    actor: &Actor,
    query: &StatisticsQuery,
) -> Result<Statistics, Error> {
    let is_allowed = match actor.scope {
        // The administrator sees totals and managers, and works as a manager for the rest.
        Scope::Admin => query.by.is_time() || query.by == Breakdown::Manager,
        Scope::Manager { .. } => query.by != Breakdown::Manager,
        Scope::Advertiser { .. } => !matches!(query.by, Breakdown::Manager | Breakdown::Advertiser),
        Scope::Website { .. } => {
            !matches!(query.by, Breakdown::Manager | Breakdown::Advertiser | Breakdown::Website)
        }
    };
    if !is_allowed {
        return Err(Error::Forbidden);
    }
    let db = &app.db;
    let preferences = Preferences::load(db, actor.account.id).await?;
    let Selection { condition, path } = Selection::of(app, actor, query).await?;
    let timezone = preferences.timezone;
    let period = Period::resolve(db, &condition, query.from, query.to, timezone).await?;
    let mut counts = counts(db, query.by, &condition, &period).await?;
    let total: Counts = counts.values().copied().sum();

    let rows = if query.by.is_time() {
        timeline(query.by, &period, preferences.week_start_day, counts)
    } else {
        let mut objects = match inventory(db, actor, query).await? {
            Some(objects) => objects,
            None => names(db, actor, query.by, condition.clone()).await?,
        };
        let is_counted = |id: &i64| counts.contains_key(&id.to_string());
        let is_unknown = |key: &String| {
            key.parse::<i64>().is_ok_and(|id| id > DIRECT && !objects.contains_key(&id))
        };
        // Banners that were in this campaign then.
        if counts.keys().any(is_unknown) {
            let found = names(db, actor, query.by, condition).await?;
            objects.extend(found.into_iter().filter(|(id, _)| is_counted(id)));
        }
        // Only what had anything in this period, if it belongs to somebody else.
        if inventory_is_foreign(actor, query) {
            objects.retain(|id, _| is_counted(id));
        }
        let deleted = format!("Deleted {}s", query.by.name().to_lowercase());
        for (id, name) in [(DIRECT, "Direct selection"), (DELETED, &deleted)] {
            if is_counted(&id) {
                objects.insert(id, name.to_owned());
            }
        }
        let mut objects: Vec<_> = objects.into_iter().collect();
        // What has no name of its own comes last.
        objects.sort_by_cached_key(|(id, name)| {
            (*id == DELETED, *id == DIRECT, name.to_lowercase(), *id)
        });
        objects
            .into_iter()
            .map(|(id, name)| {
                let key = id.to_string();
                let counts = counts.remove(&key).unwrap_or_default();
                (key, name, counts)
            })
            .collect()
    };
    let rows = rows
        .into_iter()
        .map(|(key, name, counts)| StatisticsRow { key, name, figures: counts.figures() })
        .collect();
    Ok(Statistics {
        from: period.from,
        to: period.to,
        path,
        columns: columns(app, &preferences),
        rows,
        total: total.figures(),
    })
}

fn inventory_is_foreign(actor: &Actor, query: &StatisticsQuery) -> bool {
    let is_ads = query.advertiser.or(query.campaign).or(query.banner).is_some();
    let is_space = query.website.or(query.zone).is_some();
    match actor.scope {
        Scope::Advertiser { .. } if query.by.is_inventory() => true,
        Scope::Website { .. } if !query.by.is_inventory() => true,
        _ if query.by.is_inventory() => is_ads,
        _ => is_space,
    }
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<StatisticsQuery>,
) -> Result<Json<Statistics>, Error> {
    Ok(Json(collect(&app, &actor, &query).await?))
}

pub fn cell(column: StatisticsColumn, figures: &Figures) -> Cell {
    use StatisticsColumn::*;
    match column {
        Requests => Cell::Integer(figures.requests),
        Impressions => Cell::Integer(figures.impressions),
        Clicks => Cell::Integer(figures.clicks),
        Ctr => Cell::Percent(figures.ctr),
        Conversions => Cell::Integer(figures.conversions),
        PendingConversions => Cell::Integer(figures.pending_conversions),
        ImpressionSr => Cell::Percent(figures.impression_sr),
        ClickSr => Cell::Percent(figures.click_sr),
        Revenue => Cell::Money(figures.revenue),
        BasketValue => Cell::Money(figures.basket_value),
        Items => Cell::Integer(figures.items),
        Ecpm => Cell::Money(figures.ecpm),
        Ecpc => Cell::Money(figures.ecpc),
        Ecps => Cell::Money(figures.ecps),
    }
}

/// The statistics as a table, as in exports and reports.
pub fn table(by: Breakdown, statistics: &Statistics) -> Table {
    let mut headers = vec![by.name().to_owned()];
    headers.extend(statistics.columns.iter().map(|column| column.label().to_owned()));
    let line = |first: Cell, figures: &Figures| {
        let figures = statistics.columns.iter().map(|column| cell(*column, figures));
        std::iter::once(first).chain(figures).collect::<Vec<_>>()
    };
    let mut rows: Vec<_> = statistics
        .rows
        .iter()
        .map(|row| {
            let first = match row.key.parse() {
                Ok(day) if by == Breakdown::Day => Cell::Date(day),
                _ => Cell::Text(row.name.clone()),
            };
            line(first, &row.figures)
        })
        .collect();
    rows.push(line(Cell::Text("Total".into()), &statistics.total));
    Table { title: None, headers, rows }
}

pub fn parameters(statistics: &Statistics) -> Vec<(String, String)> {
    about(statistics.from, statistics.to, &statistics.path)
}

fn about(from: NaiveDate, to: NaiveDate, path: &[Crumb]) -> Vec<(String, String)> {
    let mut parameters = vec![("Period".to_owned(), format!("{from} to {to}"))];
    let path = path.iter().map(|crumb| (crumb.kind.name().to_owned(), crumb.name.clone()));
    parameters.extend(path);
    parameters
}

async fn export(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<StatisticsQuery>,
) -> Result<sheets::Download, Error> {
    let statistics = collect(&app, &actor, &query).await?;
    let sheet = Sheet {
        name: "Statistics".into(),
        parameters: parameters(&statistics),
        tables: vec![table(query.by, &statistics)],
    };
    let name = format!("statistics-{}-{}", statistics.from, statistics.to);
    sheets::workbook(&name, "Statistics", &[sheet])
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct VideoRow {
    pub key: String,
    pub name: String,
    pub impressions: i64,
    /// How often each event happened.
    pub events: BTreeMap<String, i64>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct VideoStatistics {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub path: Vec<Crumb>,
    pub rows: Vec<VideoRow>,
    pub total: BTreeMap<String, i64>,
}

/// What players report, in the order it happens.
const VIDEO_EVENTS: [(&str, &str); 13] = [
    ("start", "Started"),
    ("firstquartile", "25%"),
    ("midpoint", "50%"),
    ("thirdquartile", "75%"),
    ("complete", "Completed"),
    ("mute", "Muted"),
    ("unmute", "Unmuted"),
    ("pause", "Paused"),
    ("resume", "Resumed"),
    ("replay", "Replayed"),
    ("fullscreen", "Full screen"),
    ("stop", "Stopped"),
    ("skip", "Skipped"),
];

async fn video(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<StatisticsQuery>,
) -> Result<Json<VideoStatistics>, Error> {
    Ok(Json(collect_video(&app, &actor, &query).await?))
}

async fn video_export(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<StatisticsQuery>,
) -> Result<sheets::Download, Error> {
    let statistics = collect_video(&app, &actor, &query).await?;
    let line = |name: &str, impressions: i64, events: &BTreeMap<String, i64>| {
        let count = |event: &str| events.get(event).copied().unwrap_or(0);
        let started = count("start");
        let rate = if started > 0 { count("complete") as f64 / started as f64 } else { 0.0 };
        let mut cells = vec![Cell::Text(name.to_owned()), Cell::Integer(impressions)];
        cells.extend(VIDEO_EVENTS.iter().map(|(event, _)| Cell::Integer(count(event))));
        cells.push(Cell::Percent(rate));
        cells
    };
    let mut headers = vec![query.by.name().to_owned(), "Impressions".to_owned()];
    headers.extend(VIDEO_EVENTS.iter().map(|(_, title)| (*title).to_owned()));
    headers.push("Completion rate".to_owned());
    let rows = statistics.rows.iter();
    let mut rows: Vec<_> = rows.map(|row| line(&row.name, row.impressions, &row.events)).collect();
    let impressions = statistics.rows.iter().map(|row| row.impressions).sum();
    rows.push(line("Total", impressions, &statistics.total));
    let sheet = Sheet {
        name: "Video".into(),
        parameters: about(statistics.from, statistics.to, &statistics.path),
        tables: vec![Table { title: None, headers, rows }],
    };
    let name = format!("video-{}-{}", statistics.from, statistics.to);
    sheets::workbook(&name, "Video", &[sheet])
}

/// What players report about videos: how far they were watched and what viewers did.
async fn collect_video(
    app: &App,
    actor: &Actor,
    query: &StatisticsQuery,
) -> Result<VideoStatistics, Error> {
    let statistics = collect(app, actor, query).await?;
    let preferences = Preferences::load(&app.db, actor.account.id).await?;
    let (from, to, timezone) = (statistics.from, statistics.to, preferences.timezone);
    let period = Period { from, to, timezone };
    let condition = Selection::of(app, actor, query).await?.condition;
    let start = Expr::col((video_stat::Entity, video_stat::Column::IntervalStart));
    let zone = Expr::col((video_stat::Entity, video_stat::Column::ZoneId));
    let rows: Vec<(String, String, i64)> = facts::<video_stat::Entity>(
        video_stat::Column::CampaignId,
        video_stat::Column::BannerId,
        video_stat::Column::ZoneId,
    )
    .select_only()
    .expr_as(key_of(query.by, start, zone, timezone), KEY)
    .column(video_stat::Column::Event)
    .expr_as(sum(video_stat::Column::Count), "number")
    .filter(condition)
    .filter(video_stat::Column::IntervalStart.gte(period.start()))
    .filter(video_stat::Column::IntervalStart.lt(period.end()))
    .group_by(Expr::col(Alias::new(KEY)))
    .group_by(video_stat::Column::Event)
    .order_by_asc(Expr::col(Alias::new(KEY)))
    .into_tuple()
    .all(&app.db)
    .await?;
    let mut events: HashMap<String, BTreeMap<String, i64>> = HashMap::new();
    let mut total = BTreeMap::new();
    for (key, event, number) in rows {
        let key = match key.parse::<NaiveDate>() {
            Ok(day) if query.by == Breakdown::Week => {
                week_of(day, preferences.week_start_day).to_string()
            }
            _ => key,
        };
        *events.entry(key).or_default().entry(event.clone()).or_default() += number;
        *total.entry(event).or_default() += number;
    }
    let rows = statistics.rows.into_iter().filter_map(|row| {
        let events = events.remove(&row.key);
        // Objects without video are of no interest here, but gaps in time are.
        (query.by.is_time() || events.is_some()).then(|| VideoRow {
            key: row.key,
            name: row.name,
            impressions: row.figures.impressions,
            events: events.unwrap_or_default(),
        })
    });
    Ok(VideoStatistics { from, to, rows: rows.collect(), path: statistics.path, total })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    fn period(from: &str, to: &str) -> Period {
        Period { from: day(from), to: day(to), timezone: chrono_tz::Europe::Stockholm }
    }

    fn clicks(entries: &[(&str, i64)]) -> BTreeMap<String, Counts> {
        let counts = |clicks| Counts { clicks, ..Counts::default() };
        entries.iter().map(|(key, clicks)| ((*key).to_owned(), counts(*clicks))).collect()
    }

    fn keys(rows: &[(String, String, Counts)]) -> Vec<(&str, i64)> {
        rows.iter().map(|(key, _, counts)| (key.as_str(), counts.clicks)).collect()
    }

    #[test]
    fn days_are_local_even_when_clocks_change() {
        let spring = period("2026-03-29", "2026-03-29");
        assert_eq!((spring.end() - spring.start()).num_hours(), 23);
        let autumn = period("2026-10-25", "2026-10-25");
        assert_eq!((autumn.end() - autumn.start()).num_hours(), 25);
    }

    #[test]
    fn gaps_are_filled() {
        let counts = clicks(&[("2026-01-31", 3)]);
        let days = timeline(Breakdown::Day, &period("2026-01-30", "2026-02-01"), 1, counts.clone());
        assert_eq!(keys(&days), [("2026-01-30", 0), ("2026-01-31", 3), ("2026-02-01", 0)]);
        // A span from the end of a month must not skip the shorter next one.
        let months = clicks(&[("2026-02", 1)]);
        let months = timeline(Breakdown::Month, &period("2026-01-31", "2026-03-01"), 1, months);
        assert_eq!(keys(&months), [("2026-01", 0), ("2026-02", 1), ("2026-03", 0)]);
        let hours =
            timeline(Breakdown::Hour, &period("2026-01-30", "2026-01-30"), 1, clicks(&[("09", 2)]));
        assert_eq!((hours.len(), hours[9].2.clicks), (24, 2));
    }

    #[test]
    fn weeks_begin_when_the_account_says() {
        // The 14th of December 2026 is a Monday.
        assert_eq!(week_of(day("2026-12-20"), 1), day("2026-12-14"));
        assert_eq!(week_of(day("2026-12-20"), 0), day("2026-12-20"));
        assert_eq!(week_of(day("2026-12-14"), 1), day("2026-12-14"));
        let counts = || clicks(&[("2026-12-19", 1), ("2026-12-20", 2), ("2026-12-21", 4)]);
        let span = period("2026-12-19", "2026-12-21");
        let monday = timeline(Breakdown::Week, &span, 1, counts());
        assert_eq!(keys(&monday), [("2026-12-14", 3), ("2026-12-21", 4)]);
        let sunday = timeline(Breakdown::Week, &span, 0, counts());
        assert_eq!(keys(&sunday), [("2026-12-13", 1), ("2026-12-20", 6)]);
        let weekdays = timeline(Breakdown::Weekday, &span, 1, clicks(&[("1", 5), ("2", 7)]));
        assert_eq!((weekdays[0].1.as_str(), weekdays[0].2.clicks), ("Monday", 7));
        assert_eq!((weekdays[6].1.as_str(), weekdays[6].2.clicks), ("Sunday", 5));
    }

    #[test]
    fn ratios_cope_with_nothing() {
        let figures = Counts::default().figures();
        assert_eq!((figures.ctr, figures.ecpm, figures.click_sr), (0.0, 0.0, 0.0));
        let counts = Counts {
            impressions: 2000,
            clicks: 10,
            conversions: 4,
            after_click: 1,
            revenue: Decimal::from(5),
            ..Counts::default()
        };
        let figures = counts.figures();
        assert_eq!((figures.ctr, figures.ecpm, figures.ecpc), (0.005, 2.5, 0.5));
        assert_eq!((figures.ecps, figures.click_sr), (1.25, 0.1));
    }
}
