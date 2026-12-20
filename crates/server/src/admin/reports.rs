//! Reports as spreadsheets, the same five as in Revive.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Query, State};
use axum::routing::get;
use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use chrono_tz::Tz;
use reoxide_entity::enums::{CampaignStatus, ConversionAction, ConversionStatus, VariableType};
use reoxide_entity::{ad_stat, advertiser, banner, campaign, conversion, tracker_variable};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use sea_orm::{ColumnTrait, Condition, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder};
use serde::Deserialize;

use super::access::{Actor, Scope};
use super::conversions::{Found, label, load, selected, values_of, visible_variables};
use super::error::Error;
use super::sheets::{Cell, Download, Sheet, Table, workbook};
use super::statistics::{
    Breakdown, Period, Selection, StatisticsQuery, collect, counts, parameters, table,
};
use crate::app::App;
use crate::preferences::Preferences;
use crate::timezone::first_moment;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/reports/advertising-analysis", get(advertising_analysis))
        .route("/reports/campaign-analysis", get(campaign_analysis))
        .route("/reports/campaign-delivery", get(campaign_delivery))
        .route("/reports/conversion-tracking", get(conversion_tracking))
        .route("/reports/account-breakdown", get(account_breakdown))
}

#[derive(Debug, Clone, Deserialize)]
struct ReportQuery {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    advertiser: Option<i64>,
    campaign: Option<i64>,
    website: Option<i64>,
    /// Names of the wanted sheets, separated by commas.
    #[serde(default)]
    sheets: String,
}

impl ReportQuery {
    fn wants(&self, sheet: &str) -> bool {
        self.sheets.split(',').any(|wanted| wanted == sheet)
    }

    fn by(&self, by: Breakdown) -> StatisticsQuery {
        StatisticsQuery {
            by,
            from: self.from,
            to: self.to,
            manager: None,
            advertiser: self.advertiser,
            campaign: self.campaign,
            banner: None,
            website: self.website,
            zone: None,
        }
    }
}

/// One sheet per breakdown that was asked for.
async fn breakdowns(
    app: &App,
    actor: &Actor,
    query: &ReportQuery,
    sheets: &[(&str, &str, Breakdown)],
) -> Result<Vec<Sheet>, Error> {
    let mut pages = Vec::new();
    for (id, name, by) in sheets {
        if !query.wants(id) {
            continue;
        }
        let statistics = collect(app, actor, &query.by(*by)).await?;
        pages.push(Sheet {
            name: (*name).to_owned(),
            parameters: parameters(&statistics),
            tables: vec![table(*by, &statistics)],
        });
    }
    if pages.is_empty() { Err(Error::field("sheets", "Select at least one")) } else { Ok(pages) }
}

async fn advertising_analysis(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<ReportQuery>,
) -> Result<Download, Error> {
    if !matches!(actor.scope, Scope::Manager { .. } | Scope::Website { .. }) {
        return Err(Error::Forbidden);
    }
    let sheets = [
        ("daily", "Daily breakdown", Breakdown::Day),
        ("campaign", "Campaign breakdown", Breakdown::Campaign),
        ("zone", "Zone breakdown", Breakdown::Zone),
    ];
    let pages = breakdowns(&app, &actor, &query, &sheets).await?;
    workbook("advertising-analysis", "Advertising analysis report", &pages)
}

async fn campaign_analysis(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<ReportQuery>,
) -> Result<Download, Error> {
    if !matches!(actor.scope, Scope::Manager { .. } | Scope::Advertiser { .. }) {
        return Err(Error::Forbidden);
    }
    if query.campaign.is_none() {
        return Err(Error::field("campaign", "Required"));
    }
    let sheets = [
        ("daily", "Daily breakdown", Breakdown::Day),
        ("banner", "Banner breakdown", Breakdown::Banner),
        ("zone", "Zone breakdown", Breakdown::Zone),
    ];
    let pages = breakdowns(&app, &actor, &query, &sheets).await?;
    workbook("campaign-analysis", "Campaign analysis report", &pages)
}

async fn account_breakdown(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<ReportQuery>,
) -> Result<Download, Error> {
    actor.admin()?;
    let statistics = collect(&app, &actor, &query.by(Breakdown::Manager)).await?;
    let mut headers = vec!["Manager".to_owned()];
    headers.extend(["Impressions", "Clicks", "Conversions"].map(str::to_owned));
    let rows = statistics.rows.iter().map(|row| {
        let figures = &row.figures;
        vec![
            Cell::Text(row.name.clone()),
            Cell::Integer(figures.impressions),
            Cell::Integer(figures.clicks),
            Cell::Integer(figures.conversions),
        ]
    });
    let sheet = Sheet {
        name: "Account breakdown".into(),
        parameters: parameters(&statistics),
        tables: vec![Table { title: None, headers, rows: rows.collect() }],
    };
    workbook("account-breakdown", "Account breakdown", &[sheet])
}

/// How a campaign does compared to an even delivery over all its days.
#[derive(Debug, Clone, Copy, Default)]
struct Pace {
    booked: i64,
    /// First and last day of the campaign.
    days: (NaiveDate, NaiveDate),
    today: NaiveDate,
    delivered: i64,
    delivered_today: i64,
    delivered_yesterday: i64,
    /// Yesterday up to the current time.
    delivered_yesterday_so_far: i64,
}

impl Pace {
    fn total_days(&self) -> i64 {
        (self.days.1 - self.days.0).num_days() + 1
    }

    /// Days that are over.
    fn past_days(&self) -> i64 {
        (self.today - self.days.0).num_days().clamp(0, self.total_days())
    }

    fn until_last_night(&self) -> f64 {
        (self.delivered - self.delivered_today) as f64
    }

    /// Share of the booked impressions that is ahead of schedule, or behind.
    fn overall(&self) -> f64 {
        if self.past_days() == 0 || self.booked == 0 {
            return 0.0;
        }
        let expected = self.past_days() as f64 / self.total_days() as f64;
        self.until_last_night() / self.booked as f64 - expected
    }

    /// Where the campaign ends up if the rest of its days go like today.
    fn current(&self) -> Option<f64> {
        if self.past_days() == 0 || self.booked == 0 {
            return Some(0.0);
        }
        if self.delivered_yesterday_so_far == 0 {
            return None;
        }
        let growth = self.delivered_yesterday as f64 / self.delivered_yesterday_so_far as f64;
        let per_day = self.delivered_today as f64 * growth;
        let remaining = (self.total_days() - self.past_days()) as f64;
        let total = per_day * remaining + self.until_last_night();
        Some(total / self.booked as f64 - 1.0)
    }
}

/// Every campaign that was live in the period, and whether it keeps up.
async fn campaign_delivery(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<ReportQuery>,
) -> Result<Download, Error> {
    let manager_id = actor.manager()?;
    let db = &app.db;
    let timezone = Preferences::load(db, actor.account.id).await?.timezone;
    let selection = Selection::of(&app, &actor, &query.by(Breakdown::Campaign)).await?;
    let condition = &selection.condition;
    let period = Period::resolve(db, condition, query.from, query.to, timezone).await?;

    let mut campaigns = campaign::Entity::find()
        .inner_join(advertiser::Entity)
        .filter(advertiser::Column::ManagerId.eq(manager_id))
        .filter(
            Condition::any()
                .add(campaign::Column::StartsAt.is_null())
                .add(campaign::Column::StartsAt.lt(period.end())),
        )
        .filter(
            Condition::any()
                .add(campaign::Column::EndsAt.is_null())
                .add(campaign::Column::EndsAt.gte(period.start())),
        );
    if let Some(id) = query.advertiser {
        campaigns = campaigns.filter(advertiser::Column::Id.eq(id));
    }
    let campaigns = campaigns.order_by_asc(campaign::Column::Name).all(db).await?;

    let now = Utc::now();
    let today = now.with_timezone(&timezone).date_naive();
    let yesterday = today - Duration::days(1);
    let day = |day: NaiveDate| Period { from: day, to: day, timezone };
    let everything = Period::resolve(db, condition, None, None, timezone).await?;
    let delivered = counts(db, Breakdown::Campaign, condition, &everything).await?;
    let of_today = counts(db, Breakdown::Campaign, condition, &day(today)).await?;
    let of_yesterday = counts(db, Breakdown::Campaign, condition, &day(yesterday)).await?;
    let same_time = first_moment(yesterday, timezone)
        + Duration::hours(now.with_timezone(&timezone).hour().into());
    let so_far = condition.clone().add(ad_stat::Column::IntervalStart.lt(same_time));
    let so_far = impressions_by_campaign(&app, so_far, &day(yesterday)).await?;

    let targeted: Vec<i64> = banner::Entity::find()
        .filter(banner::Column::CampaignId.is_in(campaigns.iter().map(|campaign| campaign.id)))
        .all(db)
        .await?
        .into_iter()
        .filter(|banner| !banner.rules.0.is_empty())
        .map(|banner| banner.campaign_id)
        .collect();
    let impressions = |counts: &BTreeMap<String, super::statistics::Counts>, id: i64| {
        counts.get(&id.to_string()).map_or(0, |counts| counts.impressions)
    };
    let local = |time: DateTime<Utc>| time.with_timezone(&timezone).date_naive();
    let rows = campaigns.iter().map(|campaign| {
        let delivered = impressions(&delivered, campaign.id);
        let booked = campaign.target_impressions.unwrap_or(0);
        let is_contract = campaign.priority > 0;
        let complete =
            (is_contract && booked > 0 && delivered > 0).then(|| delivered as f64 / booked as f64);
        let dates = campaign.starts_at.zip(campaign.ends_at);
        let pace = dates.filter(|_| is_contract && booked > 0).map(|(start, end)| Pace {
            booked,
            days: (local(start), local(end)),
            today,
            delivered,
            delivered_today: impressions(&of_today, campaign.id),
            delivered_yesterday: impressions(&of_yesterday, campaign.id),
            delivered_yesterday_so_far: so_far.get(&campaign.id).copied().unwrap_or(0),
        });
        let text = |text: &str| Cell::Text(text.to_owned());
        let date = |time: Option<DateTime<Utc>>| time.map_or(Cell::Empty, |t| Cell::Date(local(t)));
        let share = |share: Option<f64>| share.map_or(Cell::Empty, Cell::Percent);
        vec![
            Cell::Text(campaign.name.clone()),
            text(if targeted.contains(&campaign.id) { "Targeted" } else { "Run of site" }),
            text(if campaign.status == CampaignStatus::Running { "Running" } else { "Stopped" }),
            text(match campaign.priority {
                1.. => "Contract",
                -1 => "Override",
                _ => "Remnant",
            }),
            date(campaign.starts_at),
            date(campaign.ends_at),
            if booked > 0 { Cell::Integer(booked) } else { text("-") },
            Cell::Integer(delivered),
            share(complete),
            share(pace.map(|pace| pace.overall())),
            share(pace.and_then(|pace| pace.current())),
        ]
    });
    let headers = [
        "Campaign",
        "Type",
        "Status",
        "Priority",
        "Start date",
        "End date",
        "Booked impressions",
        "Delivered impressions",
        "% complete",
        "Overall +/-",
        "Current +/-",
    ];
    let mut about = vec![("Period".to_owned(), format!("{} to {}", period.from, period.to))];
    about.extend(selection.path.into_iter().map(|crumb| ("Limited to".to_owned(), crumb.name)));
    let sheet = Sheet {
        name: "Campaign delivery".into(),
        parameters: about,
        tables: vec![Table {
            title: None,
            headers: headers.map(str::to_owned).to_vec(),
            rows: rows.collect(),
        }],
    };
    workbook("campaign-delivery", "Campaign delivery report", &[sheet])
}

async fn impressions_by_campaign(
    app: &App,
    condition: Condition,
    period: &Period,
) -> Result<HashMap<i64, i64>, Error> {
    use super::statistics::facts;
    use sea_orm::QuerySelect;
    let rows: Vec<(i64, i64)> = facts::<ad_stat::Entity>(
        ad_stat::Column::CampaignId,
        ad_stat::Column::BannerId,
        ad_stat::Column::ZoneId,
    )
    .select_only()
    .column(campaign::Column::Id)
    .expr_as(super::links::sum(ad_stat::Column::Impressions), "impressions")
    .filter(condition)
    .filter(ad_stat::Column::IntervalStart.gte(period.start()))
    .filter(ad_stat::Column::IntervalStart.lt(period.end()))
    .group_by(campaign::Column::Id)
    .into_tuple()
    .all(&app.db)
    .await?;
    Ok(rows.into_iter().collect())
}

const STATUSES: [(ConversionStatus, &str); 6] = [
    (ConversionStatus::Ignored, "Ignored"),
    (ConversionStatus::Pending, "Pending"),
    (ConversionStatus::OnHold, "On hold"),
    (ConversionStatus::Approved, "Approved"),
    (ConversionStatus::Disapproved, "Disapproved"),
    (ConversionStatus::Duplicate, "Duplicate"),
];

/// More than this is not a report anybody reads, and would not fit into memory.
const MAX_CONVERSIONS: u64 = 200_000;

/// A tracker with its conversions, in time order.
struct Tracked {
    name: String,
    variables: Vec<tracker_variable::Model>,
    conversions: Vec<Found>,
}

struct ConversionData {
    trackers: Vec<Tracked>,
    values: HashMap<i64, HashMap<i64, String>>,
    period: Period,
}

async fn conversion_tracking(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(query): Query<ReportQuery>,
) -> Result<Download, Error> {
    if actor.scope == Scope::Admin {
        return Err(Error::Forbidden);
    }
    let db = &app.db;
    let Selection { condition, path } =
        Selection::of(&app, &actor, &query.by(Breakdown::Day)).await?;
    let timezone = Preferences::load(db, actor.account.id).await?.timezone;
    let period = Period::resolve(db, &condition, query.from, query.to, timezone).await?;
    let conversions = selected(&condition, &period);
    if conversions.clone().count(db).await? > MAX_CONVERSIONS {
        return Err(Error::field("from", "Too many conversions. Choose a shorter period"));
    }
    let found = load(
        db,
        &actor,
        conversions
            .order_by_asc(conversion::Column::ConvertedAt)
            .order_by_asc(conversion::Column::Id),
    )
    .await?;
    let ids: Vec<i64> = found.iter().map(|found| found.conversion.id).collect();
    let mut by_tracker: BTreeMap<i64, Vec<Found>> = BTreeMap::new();
    for found in found {
        by_tracker.entry(found.conversion.tracker_id).or_default().push(found);
    }
    let tracker_ids: Vec<i64> = by_tracker.keys().copied().collect();
    let variables = visible_variables(db, &actor, &tracker_ids).await?;
    let trackers = by_tracker.into_iter().map(|(id, conversions)| Tracked {
        name: conversions[0].tracker_name.clone(),
        variables: variables.iter().filter(|v| v.tracker_id == id).cloned().collect(),
        conversions,
    });
    let data =
        ConversionData { trackers: trackers.collect(), values: values_of(db, &ids).await?, period };

    let mut about = vec![("Period".to_owned(), format!("{} to {}", period.from, period.to))];
    about.extend(path.into_iter().map(|crumb| ("Limited to".to_owned(), crumb.name)));
    let mut pages = Vec::new();
    if query.wants("performance") {
        let statistics = collect(&app, &actor, &query.by(Breakdown::Day)).await?;
        pages.push(Sheet {
            name: "Performance by day".into(),
            parameters: parameters(&statistics),
            tables: vec![table(Breakdown::Day, &statistics)],
        });
    }
    type Writer = fn(&ConversionData) -> Vec<Table>;
    let sheets: [(&str, &str, Writer); 4] = [
        ("connections", "Conversions by day", ConversionData::by_day),
        ("variables", "Variables by day", ConversionData::variables_by_day),
        ("values", "Variables by value", ConversionData::variables_by_value),
        ("detail", "Conversion detail", ConversionData::detail),
    ];
    for (id, name, tables) in sheets {
        if query.wants(id) {
            let (name, parameters) = (name.to_owned(), about.clone());
            pages.push(Sheet { name, parameters, tables: tables(&data) });
        }
    }
    if pages.is_empty() {
        return Err(Error::field("sheets", "Select at least one"));
    }
    workbook("conversion-tracking", "Conversion tracking report", &pages)
}

/// Number of approved conversions, and the sum of each numeric variable.
#[derive(Debug, Default, Clone)]
struct Sums {
    conversions: i64,
    sums: HashMap<i64, Decimal>,
}

impl ConversionData {
    fn day(&self, found: &Found) -> NaiveDate {
        found.conversion.converted_at.with_timezone(&self.period.timezone).date_naive()
    }

    fn days(&self) -> impl Iterator<Item = NaiveDate> + use<'_> {
        self.period.from.iter_days().take_while(|day| *day <= self.period.to)
    }

    fn value(&self, found: &Found, variable: i64) -> Option<&str> {
        self.values.get(&found.conversion.id)?.get(&variable).map(String::as_str)
    }

    fn by_day(&self) -> Vec<Table> {
        let tables = self.trackers.iter().map(|tracker| {
            let mut headers = vec!["Date".to_owned(), "Total".to_owned()];
            headers.extend(STATUSES.map(|(_, name)| name.to_owned()));
            let mut numbers: HashMap<(NaiveDate, ConversionStatus), i64> = HashMap::new();
            for found in &tracker.conversions {
                *numbers.entry((self.day(found), found.conversion.status)).or_default() += 1;
            }
            let rows = self.days().map(|day| {
                let of = STATUSES
                    .map(|(status, _)| numbers.get(&(day, status)).copied().unwrap_or_default());
                let mut row = vec![Cell::Date(day), Cell::Integer(of.iter().sum())];
                row.extend(of.map(Cell::Integer));
                row
            });
            Table { title: Some(tracker.name.clone()), headers, rows: rows.collect() }
        });
        tables.collect()
    }

    fn add(&self, sums: &mut Sums, found: &Found, variables: &[&tracker_variable::Model]) {
        sums.conversions += 1;
        for variable in variables {
            let value = self.value(found, variable.id).and_then(|value| value.parse().ok());
            *sums.sums.entry(variable.id).or_default() += value.unwrap_or(Decimal::ZERO);
        }
    }

    fn variables_by_day(&self) -> Vec<Table> {
        let tables = self.trackers.iter().map(|tracker| {
            let numeric = numeric(&tracker.variables);
            let mut days: HashMap<NaiveDate, Sums> = HashMap::new();
            for found in approved(tracker) {
                self.add(days.entry(self.day(found)).or_default(), found, &numeric);
            }
            let rows = self.days().map(|day| {
                let sums = days.remove(&day).unwrap_or_default();
                sum_row(Cell::Date(day), &sums, &numeric)
            });
            Table {
                title: Some(tracker.name.clone()),
                headers: sum_headers("Date", &numeric),
                rows: rows.collect(),
            }
        });
        tables.collect()
    }

    fn variables_by_value(&self) -> Vec<Table> {
        let mut tables = Vec::new();
        for tracker in &self.trackers {
            let numeric = numeric(&tracker.variables);
            let grouping = tracker.variables.iter().filter(|variable| {
                !variable.is_unique && variable.data_type != VariableType::Numeric
            });
            for variable in grouping {
                let mut values: BTreeMap<&str, Sums> = BTreeMap::new();
                for found in approved(tracker) {
                    let value = self.value(found, variable.id).unwrap_or_default();
                    self.add(values.entry(value).or_default(), found, &numeric);
                }
                let rows = values
                    .iter()
                    .map(|(value, sums)| sum_row(Cell::Text((*value).to_owned()), sums, &numeric));
                tables.push(Table {
                    title: Some(format!("{} - {}", tracker.name, label(variable))),
                    headers: sum_headers("Value", &numeric),
                    rows: rows.collect(),
                });
            }
        }
        tables
    }

    fn detail(&self) -> Vec<Table> {
        let local = |time: DateTime<Utc>, timezone: Tz| {
            Cell::DateTime(time.with_timezone(&timezone).naive_local())
        };
        let timezone = self.period.timezone;
        let tables = self.trackers.iter().map(|tracker| {
            let mut headers = vec!["Conversion ID".to_owned(), "Date / time".to_owned()];
            headers.extend(tracker.variables.iter().map(|variable| label(variable).to_owned()));
            let others = [
                "Status",
                "Comment",
                "Advertiser",
                "Tracker",
                "Campaign",
                "Banner",
                "Website",
                "Zone",
                "Type",
                "Date / time of view or click",
                "IP address",
                "Country",
                "Language",
                "Host name",
                "Operating system",
                "Browser",
                "Delay",
            ];
            headers.extend(others.map(str::to_owned));
            let rows = tracker.conversions.iter().map(|found| {
                let row = &found.conversion;
                let text = |text: &str| Cell::Text(text.to_owned());
                // Ids are names, not amounts.
                let mut cells =
                    vec![Cell::Text(row.id.to_string()), local(row.converted_at, timezone)];
                cells.extend(tracker.variables.iter().map(|variable| {
                    let Some(value) = self.value(found, variable.id) else { return Cell::Empty };
                    match value.parse() {
                        Ok(number) if variable.data_type == VariableType::Numeric => {
                            Cell::Number(number)
                        }
                        _ => text(value),
                    }
                }));
                let status = STATUSES.iter().find(|(status, _)| *status == row.status);
                let delay = (row.converted_at - row.action_at).num_seconds().max(0);
                cells.extend([
                    text(status.map_or("", |(_, name)| *name)),
                    text(&row.comment),
                    text(&found.advertiser_name),
                    text(&found.tracker_name),
                    text(&found.campaign_name),
                    text(&found.banner_name),
                    text(found.website_name.as_deref().unwrap_or_default()),
                    text(found.zone_name.as_deref().unwrap_or_default()),
                    text(match row.action {
                        ConversionAction::View => "View",
                        ConversionAction::Click => "Click",
                    }),
                    local(row.action_at, timezone),
                    text(&row.ip),
                    text(&row.country),
                    text(&row.language),
                    text(&row.host),
                    text(&row.os),
                    text(&row.browser),
                    Cell::Text(format!(
                        "{}d {}h {}m {}s",
                        delay / 86_400,
                        delay / 3600 % 24,
                        delay / 60 % 60,
                        delay % 60
                    )),
                ]);
                cells
            });
            Table { title: Some(tracker.name.clone()), headers, rows: rows.collect() }
        });
        tables.collect()
    }
}

fn approved(tracker: &Tracked) -> impl Iterator<Item = &Found> {
    let conversions = tracker.conversions.iter();
    conversions.filter(|found| found.conversion.status == ConversionStatus::Approved)
}

/// Variables whose values can be added up. Unique ones are order numbers and the like.
fn numeric(variables: &[tracker_variable::Model]) -> Vec<&tracker_variable::Model> {
    let is_amount = |variable: &&tracker_variable::Model| {
        variable.data_type == VariableType::Numeric && !variable.is_unique
    };
    variables.iter().filter(is_amount).collect()
}

fn sum_headers(first: &str, variables: &[&tracker_variable::Model]) -> Vec<String> {
    let mut headers = vec![first.to_owned(), "Conversions".to_owned()];
    for variable in variables {
        let name = label(variable);
        headers.extend([format!("{name} - total"), format!("{name} - average")]);
    }
    headers
}

fn sum_row(first: Cell, sums: &Sums, variables: &[&tracker_variable::Model]) -> Vec<Cell> {
    let mut row = vec![first, Cell::Integer(sums.conversions)];
    for variable in variables {
        let sum = sums.sums.get(&variable.id).and_then(Decimal::to_f64).unwrap_or(0.0);
        let average = if sums.conversions > 0 { sum / sums.conversions as f64 } else { 0.0 };
        row.extend([Cell::Number(sum), Cell::Number(average)]);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pace() -> Pace {
        let day = |day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        Pace {
            booked: 1000,
            days: (day(1), day(10)),
            today: day(6),
            delivered: 520,
            delivered_today: 20,
            delivered_yesterday: 100,
            delivered_yesterday_so_far: 20,
        }
    }

    #[test]
    fn campaigns_on_schedule_show_no_difference() {
        assert_eq!((pace().total_days(), pace().past_days()), (10, 5));
        assert!(pace().overall().abs() < 1e-9);
        // 20 until now were 100 in the end yesterday, so today brings 100 as well.
        assert!(pace().current().unwrap().abs() < 1e-9);
    }

    #[test]
    fn campaigns_that_slow_down_end_up_behind() {
        let slow = Pace { delivered: 410, delivered_today: 10, ..pace() };
        assert!((slow.overall() + 0.1).abs() < 1e-9);
        assert!((slow.current().unwrap() + 0.35).abs() < 1e-9);
        let unknown = Pace { delivered_yesterday_so_far: 0, ..pace() };
        assert_eq!(unknown.current(), None);
    }

    #[test]
    fn campaigns_before_their_first_full_day_cannot_be_judged() {
        let new = Pace { today: pace().days.0, ..pace() };
        assert_eq!((new.overall(), new.current()), (0.0, Some(0.0)));
        let over = Pace { today: pace().days.1 + Duration::days(30), ..pace() };
        assert_eq!(over.past_days(), 10);
    }

    #[test]
    fn campaigns_without_a_booking_are_never_behind() {
        let unbooked = Pace { booked: 0, ..pace() };
        assert_eq!((unbooked.overall(), unbooked.current()), (0.0, Some(0.0)));
    }
}
