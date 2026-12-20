//! Effective revenue per thousand impressions, the common measure for campaigns that are paid in
//! different ways. Rules from Revive's `OX_Util_Utils::getEcpm`.

use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevenueType {
    /// Per thousand impressions.
    Cpm,
    /// Per click.
    Cpc,
    /// Per conversion.
    Cpa,
    /// Fixed amount per month.
    Tenancy,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub impressions: i64,
    pub clicks: i64,
    pub conversions: i64,
}

/// Ratios assumed for campaigns that have not delivered yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DefaultRatios {
    /// Clicks per impression.
    pub click: f64,
    /// Conversions per impression.
    pub conversion: f64,
}

impl Default for DefaultRatios {
    fn default() -> Self {
        Self { click: 0.005, conversion: 0.0001 }
    }
}

/// When a tenancy campaign runs. Both ends are needed to spread its revenue over time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Period {
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
}

pub fn ecpm(
    revenue_type: RevenueType,
    revenue: f64,
    totals: Totals,
    period: Period,
    now: DateTime<Utc>,
    defaults: DefaultRatios,
) -> f64 {
    let impressions = totals.impressions as f64;
    let per_action = |actions: i64, default_ratio: f64| {
        let ratio =
            if totals.impressions > 0 { actions as f64 / impressions } else { default_ratio };
        revenue * ratio * 1000.0
    };
    match revenue_type {
        RevenueType::Cpm => revenue,
        RevenueType::Cpc => per_action(totals.clicks, defaults.click),
        RevenueType::Cpa => per_action(totals.conversions, defaults.conversion),
        RevenueType::Tenancy => match (period.start, period.end) {
            (Some(start), Some(end)) if totals.impressions > 0 && end > start => {
                let today = now.date_naive().and_time(NaiveTime::MIN).and_utc();
                let total_days = days(start, end);
                let elapsed_days = days(start, today).max(0.0);
                revenue / total_days * elapsed_days / impressions * 1000.0
            }
            _ => 0.0,
        },
    }
}

fn days(start: DateTime<Utc>, end: DateTime<Utc>) -> f64 {
    ((end - start).num_seconds() as f64 / 86_400.0).ceil()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(revenue_type: RevenueType, totals: Totals) -> f64 {
        let now = "2026-12-19T10:00:00Z".parse().unwrap();
        ecpm(revenue_type, 2.0, totals, Period::default(), now, DefaultRatios::default())
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "got {actual}, want {expected}");
    }

    #[test]
    fn measured_ratios_are_used_once_there_is_delivery() {
        let totals = Totals { impressions: 10_000, clicks: 100, conversions: 5 };
        close(value(RevenueType::Cpm, totals), 2.0);
        close(value(RevenueType::Cpc, totals), 20.0);
        close(value(RevenueType::Cpa, totals), 1.0);
    }

    #[test]
    fn new_campaigns_use_the_default_ratios() {
        close(value(RevenueType::Cpc, Totals::default()), 10.0);
        close(value(RevenueType::Cpa, Totals::default()), 0.2);
    }

    #[test]
    fn tenancy_spreads_revenue_over_the_days_passed() {
        let period = Period {
            start: Some("2026-12-09T00:00:00Z".parse().unwrap()),
            end: Some("2026-12-29T00:00:00Z".parse().unwrap()),
        };
        let now = "2026-12-19T10:00:00Z".parse().unwrap();
        let totals = Totals { impressions: 1000, ..Default::default() };
        let calc = |totals, period| {
            ecpm(RevenueType::Tenancy, 200.0, totals, period, now, DefaultRatios::default())
        };
        close(calc(totals, period), 100.0);
        close(calc(Totals::default(), period), 0.0);
        close(calc(totals, Period { end: None, ..period }), 0.0);
        close(calc(totals, Period { end: period.start, ..period }), 0.0);
    }
}
