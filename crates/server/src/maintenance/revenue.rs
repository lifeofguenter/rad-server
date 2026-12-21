//! Works out the revenue of counted events.
//!
//! Revenue is always calculated from all counts of a row, never added to, so a repeated run
//! cannot change the result. Counts that arrive later clear `priced` and the row is done again, at
//! the price it had before: a new price is for the intervals that are not completed yet.
//!
//! The drainer stores counts while this runs, and each statement sees what it has committed by
//! then. A row that came after the rates were set has none, so it is left for the next run.

use chrono::{DateTime, Datelike, Days, Months, Utc};
use chrono_tz::Tz;
use reoxide_entity::enums::RevenueType;
use reoxide_entity::{ad_stat, advertiser, campaign};
use rust_decimal::Decimal;
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, QueryFilter, QuerySelect, TransactionTrait,
};

use crate::preferences::AllPreferences;
use crate::settings::Settings;
use crate::timezone::first_moment;

/// Completes the rows of all intervals before `until`.
pub async fn calculate(
    db: &DatabaseConnection,
    settings: &Settings,
    until: DateTime<Utc>,
) -> Result<(), DbErr> {
    let open = Condition::all()
        .add(ad_stat::Column::Priced.eq(false))
        .add(ad_stat::Column::IntervalStart.lt(until));
    let campaigns: Vec<i64> = ad_stat::Entity::find()
        .select_only()
        .distinct()
        .column(ad_stat::Column::CampaignId)
        .filter(open.clone())
        .into_tuple()
        .all(db)
        .await?;
    let campaigns = campaign::Entity::find()
        .filter(campaign::Column::Id.is_in(campaigns))
        .find_also_related(advertiser::Entity)
        .all(db)
        .await?;
    let preferences = AllPreferences::load(db).await?;
    for (campaign, advertiser) in campaigns {
        let timezone = advertiser.map_or(Tz::UTC, |row| preferences.of(row.account_id).timezone);
        let open = open.clone().add(ad_stat::Column::CampaignId.eq(campaign.id));
        let db = db.begin().await?;
        set_rates(&db, &campaign, open.clone()).await?;
        price_events(&db, open.clone()).await?;
        price_tenancy(&db, settings, campaign.id, timezone, open).await?;
        db.commit().await?;
    }
    // What is left has no campaign: blank impressions, and what has been deleted.
    let known = Query::select().column(campaign::Column::Id).from(campaign::Entity).to_owned();
    ad_stat::Entity::update_many()
        .col_expr(ad_stat::Column::Priced, Expr::value(true))
        .filter(open)
        .filter(ad_stat::Column::CampaignId.not_in_subquery(known))
        .exec(db)
        .await?;
    Ok(())
}

async fn intervals(
    db: &impl ConnectionTrait,
    rows: Condition,
) -> Result<Vec<DateTime<Utc>>, DbErr> {
    ad_stat::Entity::find()
        .select_only()
        .distinct()
        .column(ad_stat::Column::IntervalStart)
        .filter(rows)
        .into_tuple()
        .all(db)
        .await
}

/// Gives the price of the campaign to rows that have none yet. One that comes late gets that of
/// the others in its interval.
async fn set_rates(
    db: &impl ConnectionTrait,
    campaign: &campaign::Model,
    open: Condition,
) -> Result<(), DbErr> {
    for start in intervals(db, open.add(ad_stat::Column::Rate.is_null())).await? {
        let in_interval = Condition::all()
            .add(ad_stat::Column::IntervalStart.eq(start))
            .add(ad_stat::Column::CampaignId.eq(campaign.id));
        let earlier = ad_stat::Entity::find()
            .filter(in_interval.clone())
            .filter(ad_stat::Column::Rate.is_not_null())
            .one(db)
            .await?;
        let (rate_type, rate) = match earlier {
            Some(row) => (row.rate_type, row.rate),
            None => (campaign.revenue_type, campaign.revenue),
        };
        let price = ad_stat::ActiveModel {
            rate_type: Set(rate_type),
            rate: Set(Some(rate.unwrap_or_default())),
            ..Default::default()
        };
        ad_stat::Entity::update_many()
            .set(price)
            .filter(in_interval)
            .filter(ad_stat::Column::Rate.is_null())
            .exec(db)
            .await?;
    }
    Ok(())
}

/// Prices everything that is paid by the number of events, or not at all.
async fn price_events(db: &impl ConnectionTrait, open: Condition) -> Result<(), DbErr> {
    use ad_stat::Column::{Clicks, Conversions, Impressions, Priced, Rate, RateType, Revenue};
    let amount = |count: ad_stat::Column| Expr::col(count).mul(Expr::col(Rate));
    let revenue =
        Expr::case(RateType.eq(RevenueType::Cpm), amount(Impressions).div(Decimal::ONE_THOUSAND))
            .case(RateType.eq(RevenueType::Cpc), amount(Clicks))
            .case(RateType.eq(RevenueType::Cpa), amount(Conversions))
            .finally(Decimal::ZERO);
    let is_counted =
        Condition::any().add(RateType.is_null()).add(RateType.ne(RevenueType::Tenancy));
    ad_stat::Entity::update_many()
        .col_expr(Revenue, revenue.into())
        .col_expr(Priced, Expr::value(true))
        .filter(open)
        .filter(Rate.is_not_null())
        .filter(is_counted)
        .exec(db)
        .await?;
    Ok(())
}

/// A fixed amount per month is spread evenly over its intervals, and within an interval over all
/// rows of the campaign. A late row changes the share of the others, so all are done again.
async fn price_tenancy(
    db: &impl ConnectionTrait,
    settings: &Settings,
    campaign_id: i64,
    timezone: Tz,
    open: Condition,
) -> Result<(), DbErr> {
    let open = open.add(ad_stat::Column::RateType.eq(RevenueType::Tenancy));
    for start in intervals(db, open).await? {
        // Only the rows that are locked share the amount, and get their share.
        let in_interval = Condition::all()
            .add(ad_stat::Column::IntervalStart.eq(start))
            .add(ad_stat::Column::CampaignId.eq(campaign_id))
            .add(ad_stat::Column::Rate.is_not_null());
        let rows = ad_stat::Entity::find().filter(in_interval.clone()).lock_exclusive();
        let rows = rows.all(db).await?;
        let monthly = rows.iter().find_map(|row| row.rate).unwrap_or_default();
        let hours = Decimal::from(settings.priority.interval().minutes()) / Decimal::from(60);
        let share = monthly * hours / hours_in_month(start, timezone) / Decimal::from(rows.len());
        ad_stat::Entity::update_many()
            .col_expr(ad_stat::Column::Revenue, Expr::value(share))
            .col_expr(ad_stat::Column::Priced, Expr::value(true))
            .filter(in_interval)
            .exec(db)
            .await?;
    }
    Ok(())
}

/// Real hours, so months in which clocks change are an hour longer or shorter.
fn hours_in_month(at: DateTime<Utc>, timezone: Tz) -> Decimal {
    let local = at.with_timezone(&timezone).date_naive();
    let first = local - Days::new(u64::from(local.day0()));
    let next = first + Months::new(1);
    let length = first_moment(next, timezone) - first_moment(first, timezone);
    Decimal::from(length.num_hours())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_have_the_hours_of_their_timezone() {
        let hours = |date: &str, timezone| {
            hours_in_month(format!("{date}T12:00:00Z").parse().unwrap(), timezone)
        };
        assert_eq!(hours("2026-12-31", Tz::UTC), Decimal::from(744));
        assert_eq!(hours("2027-02-10", Tz::UTC), Decimal::from(672));
        assert_eq!(hours("2026-03-10", Tz::Europe__Stockholm), Decimal::from(743));
        assert_eq!(hours("2026-10-10", Tz::Europe__Stockholm), Decimal::from(745));
        // Already the next month in Stockholm.
        let late = "2026-02-28T23:30:00Z".parse().unwrap();
        assert_eq!(hours_in_month(late, Tz::Europe__Stockholm), Decimal::from(743));
    }
}
