//! Turns the impressions requested from a zone into selection priorities, and corrects them for
//! past over- and under-delivery.
//!
//! Rules from Revive's `OA_Maintenance_Priority_AdServer_Task_PriorityCompensation`.

/// Priority factors stay between `1 / MAX_FACTOR` and `MAX_FACTOR`.
pub const MAX_FACTOR: f64 = 2_147_483_647.0;
const MIN_FACTOR: f64 = 1.0 / MAX_FACTOR;

/// Relative change of an ad's share of the zone below which its traffic counts as steady.
const STEADY_TRAFFIC: f64 = 0.1;

/// Applied each interval to an ad that should have delivered but did not.
const BOOST: f64 = 10.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    /// 0 stands for direct selection, which is never compensated.
    pub id: i64,
    /// Impressions the zone is expected to have in the interval.
    pub available: f64,
    /// Whether the zone had traffic recently. If not, `available` is a default.
    pub active: bool,
    pub ads: Vec<ZoneAd>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ZoneAd {
    pub ad_id: i64,
    pub required: f64,
    pub requested: f64,
    /// False if campaigns with a higher priority took the whole zone.
    pub to_be_delivered: bool,
    /// Targeting changed since the last run, so past delivery says nothing about the future.
    pub targeting_changed: bool,
    pub past: Past,
}

/// What happened in the last interval for which a priority is on record.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Past {
    pub requested: Option<f64>,
    pub delivered: Option<f64>,
    pub to_be_delivered: Option<bool>,
    pub factor: Option<f64>,
    pub traffic_fraction: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AdPriority {
    pub ad_id: i64,
    pub zone_id: i64,
    pub required: f64,
    pub requested: f64,
    pub to_be_delivered: bool,
    pub priority: f64,
    pub factor: f64,
    pub factor_limited: bool,
    /// Share of the zone's impressions the ad received, kept for the next run.
    pub traffic_fraction: Option<f64>,
}

pub fn priorities(zone: &Zone) -> Vec<AdPriority> {
    // Ads that higher levels leave no room for do not count. Delivery goes through the levels from
    // the top, so they only get requests that the others cannot take. Revive marks these ads as
    // not to be delivered, but its delivery no longer looks at that, and they take impressions
    // away from higher levels.
    let requested: f64 =
        zone.ads.iter().filter(|ad| ad.to_be_delivered).map(|ad| ad.requested).sum();
    // Dividing by whichever is larger makes the priorities add up to at most 1. The rest is the
    // share left to lower priority campaigns.
    let room = requested.max(zone.available);
    zone.ads
        .iter()
        .map(|ad| {
            let adjustment = if zone.id == 0 {
                Adjustment { to_be_delivered: ad.to_be_delivered, ..Adjustment::NONE }
            } else {
                adjust(zone, ad)
            };
            AdPriority {
                ad_id: ad.ad_id,
                zone_id: zone.id,
                required: ad.required,
                requested: ad.requested,
                to_be_delivered: adjustment.to_be_delivered,
                priority: if zone.available > 0.0 { ad.requested / room } else { 0.0 },
                factor: adjustment.factor,
                factor_limited: adjustment.limited,
                traffic_fraction: adjustment.traffic_fraction,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Adjustment {
    factor: f64,
    limited: bool,
    traffic_fraction: Option<f64>,
    to_be_delivered: bool,
}

impl Adjustment {
    const NONE: Self =
        Self { factor: 1.0, limited: false, traffic_fraction: None, to_be_delivered: true };
}

/// Revive's `_getPriorityAdjustment`.
fn adjust(zone: &Zone, ad: &ZoneAd) -> Adjustment {
    if ad.targeting_changed {
        return Adjustment::NONE;
    }
    if !ad.to_be_delivered {
        return Adjustment { to_be_delivered: false, ..Adjustment::NONE };
    }
    let past = ad.past;
    let Some(requested) = past.requested.filter(|n| *n != 0.0) else {
        return Adjustment::NONE;
    };
    let Some(delivered) = past.delivered.filter(|n| *n != 0.0) else {
        return match past.factor {
            Some(factor) if past.to_be_delivered == Some(true) && zone.active => boost(factor),
            _ => Adjustment::NONE,
        };
    };

    let fraction = (zone.available > 0.0).then(|| delivered / zone.available);
    let (factor, limited) = match past.factor {
        Some(old) => {
            let steady = past
                .traffic_fraction
                .zip(fraction)
                .is_some_and(|(before, now)| (now - before).abs() / now < STEADY_TRAFFIC);
            compensate(old, requested / delivered, steady)
        }
        None => (requested / delivered, false),
    };
    Adjustment { factor, limited, traffic_fraction: fraction, to_be_delivered: true }
}

fn boost(old: f64) -> Adjustment {
    let (factor, limited) = if old == 0.0 {
        (BOOST, false)
    } else if old * BOOST < MAX_FACTOR {
        (old * BOOST, false)
    } else if old > MAX_FACTOR {
        (MAX_FACTOR / 2.0, true)
    } else {
        (old, true)
    };
    Adjustment { factor, limited, traffic_fraction: Some(0.0), to_be_delivered: true }
}

/// Revive's `_calculateFactor`. With steady traffic the old factor is kept as long as it already
/// pushes in the right direction, so that factors do not swing from one run to the next.
fn compensate(old: f64, ratio: f64, steady: bool) -> (f64, bool) {
    if ratio == 1.0 {
        return (old, false);
    }
    let full = old * ratio;
    let (new, limited) = if !full.is_finite() {
        (old, false)
    } else if full > MAX_FACTOR {
        let halfway = old + (MAX_FACTOR - old).abs() / 2.0;
        (if halfway > MAX_FACTOR { MAX_FACTOR / 2.0 } else { halfway }, true)
    } else if full < MIN_FACTOR {
        (old - (old - MIN_FACTOR).abs() / 2.0, true)
    } else {
        (full, false)
    };
    if !steady {
        return (new, limited);
    }
    let right_direction = (ratio > 1.0 && new > 1.0) || (ratio < 1.0 && new < 1.0);
    (if right_direction { old } else { ratio }, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn zone(available: f64, ads: Vec<ZoneAd>) -> Zone {
        Zone { id: 1, available, active: true, ads }
    }

    fn ad(requested: f64, past: Past) -> ZoneAd {
        ZoneAd {
            ad_id: 1,
            required: requested,
            requested,
            to_be_delivered: true,
            targeting_changed: false,
            past,
        }
    }

    fn past(requested: f64, delivered: f64, factor: f64) -> Past {
        Past {
            requested: Some(requested),
            delivered: Some(delivered),
            to_be_delivered: Some(true),
            factor: Some(factor),
            traffic_fraction: None,
        }
    }

    fn factor(ad: ZoneAd) -> f64 {
        priorities(&zone(1000.0, vec![ad]))[0].factor
    }

    #[test]
    fn priority_is_the_requested_share_of_the_zone() {
        let result =
            priorities(&zone(1000.0, vec![ad(200.0, Past::default()), ad(300.0, Past::default())]));
        assert_eq!(result[0].priority, 0.2);
        assert_eq!(result[1].priority, 0.3);
        assert_eq!(result[0].factor, 1.0);
    }

    #[test]
    fn oversold_zones_are_scaled_to_one() {
        let result =
            priorities(&zone(100.0, vec![ad(150.0, Past::default()), ad(50.0, Past::default())]));
        assert_eq!(result[0].priority, 0.75);
        assert_eq!(result[1].priority, 0.25);
    }

    #[test]
    fn zones_without_impressions_get_no_priority() {
        let result = priorities(&zone(0.0, vec![ad(10.0, Past::default())]));
        assert_eq!(result[0].priority, 0.0);
    }

    #[test]
    fn under_delivery_raises_and_over_delivery_lowers_the_factor() {
        assert_eq!(factor(ad(100.0, past(100.0, 50.0, 1.0))), 2.0);
        assert_eq!(factor(ad(100.0, past(100.0, 200.0, 1.0))), 0.5);
        assert_eq!(factor(ad(100.0, past(100.0, 50.0, 3.0))), 6.0);
        assert_eq!(factor(ad(100.0, past(100.0, 100.0, 3.0))), 3.0);
    }

    #[test]
    fn factors_beyond_the_limits_move_halfway_towards_them() {
        let adjusted = |ad| {
            let result = &priorities(&zone(1000.0, vec![ad]))[0];
            (result.factor, result.factor_limited)
        };
        // 1e9 x 4 is above the maximum: halfway from 1e9 to the maximum.
        assert_eq!(
            adjusted(ad(100.0, past(400.0, 100.0, 1e9))),
            (1e9 + (MAX_FACTOR - 1e9) / 2.0, true)
        );
        // An old factor already above the maximum would stay above it halfway, so half the
        // maximum is used, as in Revive.
        assert_eq!(adjusted(ad(100.0, past(200.0, 100.0, 1e12))), (MAX_FACTOR / 2.0, true));
        // 1e-9 / 10 is below the minimum: halfway from 1e-9 down to the minimum.
        assert_eq!(
            adjusted(ad(100.0, past(100.0, 1000.0, 1e-9))),
            (1e-9 - (1e-9 - MIN_FACTOR) / 2.0, true)
        );
    }

    #[test]
    fn factors_too_large_to_calculate_keep_the_old_one() {
        let result = &priorities(&zone(1000.0, vec![ad(100.0, past(f64::MAX, 0.5, 4.0))]))[0];
        assert_eq!((result.factor, result.factor_limited), (4.0, false));
    }

    #[test]
    fn without_an_old_factor_the_ratio_is_used() {
        let past = Past { factor: None, ..past(100.0, 40.0, 1.0) };
        assert_eq!(factor(ad(100.0, past)), 2.5);
    }

    #[test]
    fn steady_traffic_keeps_a_factor_that_points_the_right_way() {
        let steady = |requested, delivered: f64, factor| Past {
            traffic_fraction: Some(delivered / 1000.0),
            ..past(requested, delivered, factor)
        };
        assert_eq!(factor(ad(100.0, steady(100.0, 50.0, 4.0))), 4.0);
        assert_eq!(factor(ad(100.0, steady(100.0, 50.0, 0.1))), 2.0);
    }

    #[test]
    fn ads_that_delivered_nothing_are_boosted_step_by_step() {
        assert_eq!(factor(ad(100.0, past(100.0, 0.0, 1.0))), 10.0);
        assert_eq!(factor(ad(100.0, past(100.0, 0.0, 10.0))), 100.0);
        assert_eq!(factor(ad(100.0, past(100.0, 0.0, 0.0))), 10.0);
        assert_eq!(factor(ad(100.0, past(100.0, 0.0, 1e9))), 1e9);
        assert_eq!(factor(ad(100.0, past(100.0, 0.0, 1e12))), MAX_FACTOR / 2.0);
    }

    #[test]
    fn no_boost_if_the_ad_could_not_have_delivered() {
        let not_meant = Past { to_be_delivered: Some(false), ..past(100.0, 0.0, 4.0) };
        assert_eq!(factor(ad(100.0, not_meant)), 1.0);

        let mut inactive = zone(1000.0, vec![ad(100.0, past(100.0, 0.0, 4.0))]);
        inactive.active = false;
        assert_eq!(priorities(&inactive)[0].factor, 1.0);
    }

    #[test]
    fn changed_targeting_starts_over() {
        let changed = ZoneAd { targeting_changed: true, ..ad(100.0, past(100.0, 1.0, 50.0)) };
        assert_eq!(factor(changed), 1.0);
    }

    #[test]
    fn ads_pushed_out_by_higher_levels_stay_marked() {
        let out = ZoneAd { to_be_delivered: false, ..ad(100.0, past(100.0, 1.0, 50.0)) };
        let result = priorities(&zone(1000.0, vec![out]));
        assert!(!result[0].to_be_delivered);
        assert_eq!(result[0].factor, 1.0);
    }

    #[test]
    fn direct_selection_is_not_compensated() {
        let mut direct = zone(1000.0, vec![ad(100.0, past(100.0, 1.0, 50.0))]);
        direct.id = 0;
        assert_eq!(priorities(&direct)[0].factor, 1.0);
    }

    proptest! {
        #[test]
        fn factors_stay_finite_positive_and_limited(
            requested in 1.0..1e9f64,
            delivered in 0.0..1e9f64,
            old in MIN_FACTOR..MAX_FACTOR,
            fraction in proptest::option::of(0.0..1.0f64),
        ) {
            let past = Past { traffic_fraction: fraction, ..past(requested, delivered, old) };
            let factor = factor(ad(100.0, past));
            prop_assert!(factor.is_finite() && factor > 0.0 && factor <= MAX_FACTOR, "{}", factor);
        }

        #[test]
        fn priorities_never_exceed_the_zone(
            requested in proptest::collection::vec(0.0..1e7f64, 1..20),
            available in 0.0..1e7f64,
        ) {
            let ads = requested.into_iter().map(|n| ad(n, Past::default())).collect();
            let total: f64 = priorities(&zone(available, ads)).iter().map(|ad| ad.priority).sum();
            prop_assert!(total <= 1.0 + 1e-9, "{}", total);
        }
    }
}
