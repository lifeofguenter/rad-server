//! Works out how many impressions contract campaigns need in the current operation interval, and
//! from which zones.
//!
//! Three steps, from Revive's `GetRequiredAdImpressions` and `AllocateZoneImpressions` tasks:
//! what a campaign still needs, how that spreads over its banners and the time left, and how each
//! banner's share spreads over its zones.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Duration, Utc};

use crate::ecpm::{DefaultRatios, Totals};
use crate::interval::OperationInterval;
use crate::targeting::Targeting;

/// Impressions a campaign still needs to reach its targets. Targets of 0 or less are not set.
/// With several targets, the one closest to being reached counts.
///
/// `overdelivery` is a percentage added on purpose, to make up for impressions that third parties
/// count differently.
pub fn required_impressions(
    targets: Totals,
    delivered: Totals,
    ratios: DefaultRatios,
    overdelivery: f64,
) -> f64 {
    let usual = DefaultRatios::default();
    let for_actions = |target: i64, done: i64, default_ratio: f64, usual: f64| {
        if target <= 0 || done >= target {
            return 0.0;
        }
        let ratio = if done > 0 && delivered.impressions > 0 {
            done as f64 / delivered.impressions as f64
        } else if default_ratio > 0.0 {
            default_ratio
        } else {
            // Or the campaign would need an infinite number and leave nothing to the others.
            usual
        };
        ((target - done) as f64 / ratio).ceil()
    };
    let impressions = if targets.impressions > 0 {
        (targets.impressions - delivered.impressions) as f64
    } else {
        0.0
    };
    let needed = [
        impressions,
        for_actions(targets.clicks, delivered.clicks, ratios.click, usual.click),
        for_actions(
            targets.conversions,
            delivered.conversions,
            ratios.conversion,
            usual.conversion,
        ),
    ]
    .into_iter()
    .filter(|n| *n > 0.0)
    .min_by(f64::total_cmp)
    .unwrap_or(0.0);
    needed * (1.0 + overdelivery.max(0.0) / 100.0)
}

#[derive(Debug, Clone, Copy)]
pub struct Banner<'a> {
    pub ad_id: i64,
    pub weight: u32,
    pub targeting: &'a Targeting,
    pub zones: &'a [i64],
}

/// Expected impressions of a zone for each operation interval of the week, by interval id.
pub type WeekForecast = Vec<f64>;

/// Splits what a campaign needs until `end` between its banners, and returns each banner's part
/// for the interval that contains `now`. Banners get impressions in proportion to their weight
/// and the time they may still run, and each interval in proportion to its expected traffic.
pub fn split_campaign(
    required: f64,
    end: DateTime<Utc>,
    banners: &[Banner],
    forecasts: &HashMap<i64, WeekForecast>,
    interval: OperationInterval,
    now: DateTime<Utc>,
) -> Vec<(i64, f64)> {
    let start = interval.bounds(now).start;
    let current = interval.id(now) as usize;

    let outlooks: Vec<(&Banner, Outlook)> = banners
        .iter()
        .filter(|banner| banner.weight > 0 && !banner.zones.is_empty())
        .map(|banner| {
            let forecast = combined_forecast(banner.zones, forecasts, interval);
            (banner, Outlook::new(banner.targeting, &forecast, interval, start, end))
        })
        .collect();

    let weight = |banner: &Banner, outlook: &Outlook| {
        f64::from(banner.weight) * outlook.open_intervals as f64
    };
    let total_weight: f64 = outlooks.iter().map(|(banner, outlook)| weight(banner, outlook)).sum();

    // A banner that expects impressions has an open interval and a weight above 0, so its own
    // weight makes `total_weight` positive and the division below is safe.
    outlooks
        .iter()
        .filter(|(banner, outlook)| outlook.impressions > 0.0 && banner.targeting.open_at(start))
        .map(|(banner, outlook)| {
            let total = required * weight(banner, outlook) / total_weight;
            let expected = combined_forecast(banner.zones, forecasts, interval)[current];
            (banner.ad_id, (total * expected / outlook.impressions).round())
        })
        .filter(|(_, impressions)| *impressions > 0.0)
        .collect()
}

/// What a banner can still expect until its campaign ends, leaving out the intervals in which its
/// delivery rules block it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Outlook {
    open_intervals: i64,
    impressions: f64,
}

impl Outlook {
    fn new(
        targeting: &Targeting,
        forecast: &[f64],
        interval: OperationInterval,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Self {
        if end < start {
            return Self { open_intervals: 0, impressions: 0.0 };
        }
        let count = (end - start).num_seconds() / interval.seconds() + 1;
        let per_week = forecast.len();
        let first = interval.id(start) as usize;
        let expected = |i: i64| forecast[(first + i as usize) % per_week];

        if !targeting.has_schedule() {
            let week: f64 = forecast.iter().sum();
            let full_weeks = count / per_week as i64;
            let rest: f64 = (0..count % per_week as i64).map(expected).sum();
            return Self { open_intervals: count, impressions: week * full_weeks as f64 + rest };
        }
        (0..count)
            .filter(|i| targeting.open_at(start + Duration::seconds(i * interval.seconds())))
            .fold(Self { open_intervals: 0, impressions: 0.0 }, |sum, i| Self {
                open_intervals: sum.open_intervals + 1,
                impressions: sum.impressions + expected(i),
            })
    }
}

fn combined_forecast(
    zones: &[i64],
    forecasts: &HashMap<i64, WeekForecast>,
    interval: OperationInterval,
) -> WeekForecast {
    let mut sum = vec![0.0; interval.per_week() as usize];
    for forecast in zones.iter().filter_map(|zone| forecasts.get(zone)) {
        for (total, value) in sum.iter_mut().zip(forecast) {
            *total += value;
        }
    }
    sum
}

/// A banner's need for the interval.
#[derive(Debug, Clone, PartialEq)]
pub struct Demand {
    pub ad_id: i64,
    /// Contract level of the campaign, 1 to 10.
    pub level: u8,
    pub required: f64,
    pub zones: Vec<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Allocation {
    pub ad_id: i64,
    /// 0 stands for direct selection.
    pub zone_id: i64,
    /// What the banner needs from the zone.
    pub required: f64,
    /// What it can ask for, given the competition for the zone.
    pub requested: f64,
    /// False if higher levels take the whole zone.
    pub to_be_delivered: bool,
}

/// Spreads each banner's need over its zones by expected traffic. If a zone cannot satisfy
/// everyone, higher levels are served first; the level where the impressions run out is scaled
/// down, and the ones below get nothing.
///
/// `default_forecast` stands in for zones without recent traffic.
pub fn allocate(
    demands: &[Demand],
    forecasts: &HashMap<i64, f64>,
    default_forecast: f64,
) -> Vec<Allocation> {
    let available =
        |zone: &i64| forecasts.get(zone).copied().filter(|n| *n > 0.0).unwrap_or(default_forecast);

    let mut zone_levels: HashMap<i64, BTreeMap<u8, f64>> = HashMap::new();
    let mut required: Vec<(u8, Allocation)> = Vec::new();
    for demand in demands {
        let mut push = |zone_id: i64, amount: f64| {
            let allocation = Allocation {
                ad_id: demand.ad_id,
                zone_id,
                required: amount,
                requested: amount,
                to_be_delivered: true,
            };
            required.push((demand.level, allocation));
        };
        push(0, demand.required);
        let total: f64 = demand.zones.iter().map(available).sum();
        if total <= 0.0 {
            continue;
        }
        for zone in &demand.zones {
            let amount = (demand.required * available(zone) / total).round();
            push(*zone, amount);
            *zone_levels.entry(*zone).or_default().entry(demand.level).or_default() += amount;
        }
    }

    let factors: HashMap<i64, HashMap<u8, f64>> = zone_levels
        .into_iter()
        .map(|(zone, levels)| (zone, level_factors(&levels, available(&zone))))
        .collect();

    required
        .into_iter()
        .map(|(level, allocation)| {
            let factor = factors.get(&allocation.zone_id).and_then(|levels| levels.get(&level));
            match factor {
                Some(factor) if *factor <= 0.0 && allocation.required > 0.0 => {
                    Allocation { to_be_delivered: false, ..allocation }
                }
                Some(factor) => {
                    Allocation { requested: (allocation.required * factor).round(), ..allocation }
                }
                None => allocation,
            }
        })
        .collect()
}

/// The part of its wish that each level gets from a zone, highest level first.
fn level_factors(levels: &BTreeMap<u8, f64>, available: f64) -> HashMap<u8, f64> {
    let mut left = available;
    levels
        .iter()
        .rev()
        .map(|(level, desired)| {
            let factor = if *desired > left { left / desired } else { 1.0 };
            left = (left - desired).max(0.0);
            (*level, factor)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::targeting::Rule;
    use proptest::prelude::*;
    use serde_json::json;

    fn totals(impressions: i64, clicks: i64, conversions: i64) -> Totals {
        Totals { impressions, clicks, conversions }
    }

    fn required(targets: Totals, delivered: Totals) -> f64 {
        required_impressions(targets, delivered, DefaultRatios::default(), 0.0)
    }

    fn at(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    fn hours(values: &[u8]) -> Targeting {
        let rules: Vec<Rule> = serde_json::from_value(json!([
            {"logical": "and", "type": "hour", "op": "any_of", "values": values, "timezone": "UTC"}
        ]))
        .unwrap();
        Targeting::new(&rules, |_| None).unwrap()
    }

    #[test]
    fn impression_targets_need_what_is_left() {
        assert_eq!(required(totals(1000, 0, 0), totals(400, 0, 0)), 600.0);
        assert_eq!(required(totals(1000, 0, 0), totals(1200, 0, 0)), 0.0);
        assert_eq!(required(totals(-1, -1, -1), totals(5, 0, 0)), 0.0);
    }

    #[test]
    fn click_and_conversion_targets_use_measured_or_default_ratios() {
        assert_eq!(required(totals(0, 10, 0), totals(0, 0, 0)), 2000.0);
        assert_eq!(required(totals(0, 10, 0), totals(1000, 5, 0)), 1000.0);
        assert_eq!(required(totals(0, 0, 2), totals(0, 0, 0)), 20_000.0);
        assert_eq!(required(totals(0, 10, 0), totals(1000, 10, 0)), 0.0);
        assert_eq!(
            required(totals(0, 10, 0), totals(0, 5, 0)),
            1000.0,
            "clicks without impressions must not divide by zero"
        );
    }

    #[test]
    fn the_nearest_target_counts() {
        assert_eq!(required(totals(5000, 10, 0), totals(0, 0, 0)), 2000.0);
    }

    #[test]
    fn overdelivery_is_added_on_top() {
        let targets = totals(1000, 0, 0);
        let result = required_impressions(targets, totals(0, 0, 0), DefaultRatios::default(), 5.0);
        assert!((result - 1050.0).abs() < 1e-9);
    }

    #[test]
    fn campaigns_spread_evenly_over_flat_traffic() {
        let open = Targeting::default();
        let forecasts = HashMap::from([(1, vec![100.0; 168])]);
        let banner = Banner { ad_id: 1, weight: 1, targeting: &open, zones: &[1] };
        let split = split_campaign(
            1000.0,
            at("2026-12-19T19:59:59Z"),
            &[banner],
            &forecasts,
            OperationInterval::default(),
            at("2026-12-19T10:20:00Z"),
        );
        assert_eq!(split, [(1, 100.0)]);
    }

    #[test]
    fn busy_hours_get_more() {
        let interval = OperationInterval::default();
        let now = at("2026-12-19T10:00:00Z");
        let mut forecast = vec![100.0; 168];
        forecast[interval.id(now) as usize] = 300.0;
        let forecasts = HashMap::from([(1, forecast)]);
        let open = Targeting::default();
        let banner = Banner { ad_id: 1, weight: 1, targeting: &open, zones: &[1] };
        let end = at("2026-12-19T12:59:59Z");
        let split = split_campaign(1000.0, end, &[banner], &forecasts, interval, now);
        assert_eq!(split, [(1, 600.0)]);
    }

    #[test]
    fn banners_split_by_weight_and_open_time() {
        let open = Targeting::default();
        let half = hours(&[10]);
        let forecasts = HashMap::from([(1, vec![100.0; 168])]);
        let banners = [
            Banner { ad_id: 1, weight: 1, targeting: &open, zones: &[1] },
            Banner { ad_id: 2, weight: 2, targeting: &half, zones: &[1] },
        ];
        let split = |now| {
            split_campaign(
                1000.0,
                at("2026-12-19T11:59:59Z"),
                &banners,
                &forecasts,
                OperationInterval::default(),
                at(now),
            )
        };
        // Both weigh 2 (1 x 2 hours, 2 x 1 hour). The second has to deliver all of it now.
        assert_eq!(split("2026-12-19T10:00:00Z"), [(1, 250.0), (2, 500.0)]);
        // The second is closed now and has no time left, so the first gets everything.
        assert_eq!(split("2026-12-19T11:00:00Z"), [(1, 1000.0)]);
    }

    #[test]
    fn banners_that_cannot_deliver_are_left_out() {
        let open = Targeting::default();
        let forecasts = HashMap::from([(1, vec![100.0; 168])]);
        let banners = [
            Banner { ad_id: 1, weight: 0, targeting: &open, zones: &[1] },
            Banner { ad_id: 2, weight: 1, targeting: &open, zones: &[] },
        ];
        let now = at("2026-12-19T10:00:00Z");
        let interval = OperationInterval::default();
        let end = at("2026-12-19T23:59:59Z");
        assert!(split_campaign(1000.0, end, &banners, &forecasts, interval, now).is_empty());
        let late = Banner { ad_id: 3, weight: 1, targeting: &open, zones: &[1] };
        let ended = at("2026-12-19T09:00:00Z");
        assert!(split_campaign(1000.0, ended, &[late], &forecasts, interval, now).is_empty());
    }

    #[test]
    fn long_campaigns_count_whole_weeks() {
        let forecast: Vec<f64> = (0..168).map(f64::from).collect();
        let interval = OperationInterval::default();
        let start = at("2026-12-19T10:00:00Z");
        let end = at("2027-03-03T17:59:59Z");
        let fast = Outlook::new(&Targeting::default(), &forecast, interval, start, end);
        let always: Vec<u8> = (0..24).collect();
        let slow = Outlook::new(&hours(&always), &forecast, interval, start, end);
        assert_eq!(fast, slow);
    }

    fn demand(ad_id: i64, level: u8, required: f64, zones: &[i64]) -> Demand {
        Demand { ad_id, level, required, zones: zones.to_vec() }
    }

    fn find(allocations: &[Allocation], ad_id: i64, zone_id: i64) -> Allocation {
        *allocations.iter().find(|a| a.ad_id == ad_id && a.zone_id == zone_id).unwrap()
    }

    #[test]
    fn needs_spread_over_zones_by_traffic() {
        let forecasts = HashMap::from([(1, 300.0), (2, 100.0)]);
        let result = allocate(&[demand(1, 5, 80.0, &[1, 2])], &forecasts, 10.0);
        assert_eq!(find(&result, 1, 1).requested, 60.0);
        assert_eq!(find(&result, 1, 2).requested, 20.0);
        assert_eq!(find(&result, 1, 0).requested, 80.0, "direct selection gets the full need");
    }

    #[test]
    fn higher_levels_are_served_first() {
        let forecasts = HashMap::from([(1, 100.0)]);
        let result = allocate(
            &[
                demand(1, 10, 60.0, &[1]),
                demand(2, 5, 40.0, &[1]),
                demand(3, 5, 40.0, &[1]),
                demand(4, 1, 10.0, &[1]),
            ],
            &forecasts,
            10.0,
        );
        assert_eq!(find(&result, 1, 1).requested, 60.0);
        assert_eq!(find(&result, 2, 1).requested, 20.0);
        assert_eq!(find(&result, 3, 1).requested, 20.0);
        assert!(find(&result, 3, 1).to_be_delivered);
        assert!(!find(&result, 4, 1).to_be_delivered);
        assert!(find(&result, 4, 0).to_be_delivered);
    }

    #[test]
    fn zones_without_traffic_use_the_default() {
        let result = allocate(&[demand(1, 5, 50.0, &[1])], &HashMap::from([(1, 0.0)]), 10.0);
        assert_eq!(find(&result, 1, 1).required, 50.0);
        assert_eq!(find(&result, 1, 1).requested, 10.0);
    }

    #[test]
    fn banners_without_zone_traffic_are_only_selected_directly() {
        let direct = Allocation {
            ad_id: 1,
            zone_id: 0,
            required: 50.0,
            requested: 50.0,
            to_be_delivered: true,
        };
        assert_eq!(allocate(&[demand(1, 5, 50.0, &[])], &HashMap::new(), 10.0), [direct]);
        assert_eq!(
            allocate(&[demand(1, 5, 50.0, &[1])], &HashMap::new(), 0.0),
            [direct],
            "no forecast and no default to spread the need by"
        );
    }

    /// Revive's `_allocateRequestedImpressions` leaves allocations of 0 impressions alone.
    #[test]
    fn banners_that_need_nothing_from_a_full_zone_stay_deliverable() {
        let forecasts = HashMap::from([(1, 100.0)]);
        let result = allocate(
            &[demand(1, 10, 100.0, &[1]), demand(2, 5, 0.0, &[1]), demand(3, 5, 40.0, &[1])],
            &forecasts,
            10.0,
        );
        let nothing = Allocation {
            ad_id: 2,
            zone_id: 1,
            required: 0.0,
            requested: 0.0,
            to_be_delivered: true,
        };
        assert_eq!(find(&result, 2, 1), nothing);
        let crowded_out = Allocation {
            ad_id: 3,
            zone_id: 1,
            required: 40.0,
            requested: 40.0,
            to_be_delivered: false,
        };
        assert_eq!(find(&result, 3, 1), crowded_out);
    }

    proptest! {
        #[test]
        fn zones_are_never_oversold(
            needs in proptest::collection::vec((1u8..=10, 0.0..10_000.0f64), 1..15),
            forecast in 1.0..5000.0f64,
        ) {
            let demands: Vec<Demand> = needs
                .iter()
                .enumerate()
                .map(|(i, (level, need))| demand(i as i64, *level, need.round(), &[1]))
                .collect();
            let result = allocate(&demands, &HashMap::from([(1, forecast)]), 10.0);
            let total: f64 = result
                .iter()
                .filter(|a| a.zone_id == 1 && a.to_be_delivered)
                .map(|a| a.requested)
                .sum();
            // Each banner may round up by half an impression.
            prop_assert!(total <= forecast + demands.len() as f64 / 2.0, "{} > {}", total, forecast);
        }
    }

    #[test]
    fn what_is_needed_is_always_finite() {
        let none = DefaultRatios { click: 0.0, conversion: 0.0 };
        for targets in [totals(0, 10, 0), totals(0, 0, 10)] {
            let needed = required_impressions(targets, totals(0, 0, 0), none, 0.0);
            assert_eq!(needed, required(targets, totals(0, 0, 0)), "the usual ratio instead");
        }
    }
}
