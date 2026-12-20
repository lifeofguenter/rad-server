//! Lets the priority calculation and the ad selection work against each other for a few days, to
//! check that campaigns really get what they booked.

use std::collections::HashMap;

use reoxide_core::allocation::{Demand, allocate};
use reoxide_core::compensation::{Past, Zone, ZoneAd, priorities};
use reoxide_core::select::{HasOdds, Odds, Pool, SelectConfig, select};

/// Same sequence in every run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Ad {
    odds: Odds,
    /// Share of the visitors its delivery rules let through.
    reach: f64,
}

impl HasOdds for Ad {
    fn odds(&self) -> &Odds {
        &self.odds
    }
}

struct Campaign {
    level: u8,
    /// Booked impressions, divided by the number of intervals.
    per_interval: f64,
    reach: f64,
}

/// Impressions per campaign in each interval. The last number is what was left for others.
fn simulate(campaigns: &[Campaign], traffic: u32, intervals: usize) -> Vec<Vec<f64>> {
    let mut random = Random(0x5EED_1234_5678_9ABC);
    let mut past: HashMap<i64, Past> = HashMap::new();
    let mut results: Vec<Vec<f64>> = Vec::new();
    for interval in 0..intervals {
        // Like maintenance does, plan what is still missing over the intervals that are left.
        let required = |index: usize, campaign: &Campaign| {
            let delivered: f64 = results.iter().map(|interval| interval[index]).sum();
            let missing = campaign.per_interval * intervals as f64 - delivered;
            (missing.max(0.0) / (intervals - interval) as f64).round()
        };
        let demands: Vec<Demand> = campaigns
            .iter()
            .enumerate()
            .map(|(index, campaign)| Demand {
                ad_id: index as i64 + 1,
                level: campaign.level,
                required: required(index, campaign),
                zones: vec![1],
            })
            .collect();
        let forecasts = HashMap::from([(1, f64::from(traffic))]);
        let ads = allocate(&demands, &forecasts, 10.0)
            .into_iter()
            .filter(|allocation| allocation.zone_id == 1)
            .map(|allocation| ZoneAd {
                ad_id: allocation.ad_id,
                required: allocation.required,
                requested: allocation.requested,
                to_be_delivered: allocation.to_be_delivered,
                targeting_changed: false,
                past: past.get(&allocation.ad_id).copied().unwrap_or_default(),
            })
            .collect();
        let zone = Zone { id: 1, available: f64::from(traffic), active: true, ads };
        let calculated = priorities(&zone);

        let mut pool = Pool::default();
        for priority in &calculated {
            let campaign = &campaigns[priority.ad_id as usize - 1];
            let odds = Odds {
                ad_id: priority.ad_id,
                campaign_id: priority.ad_id,
                weight: 1,
                campaign_weight: 1,
                priority: priority.priority,
                priority_factor: priority.factor,
                ecpm: 0.0,
                revenue_type: None,
            };
            pool.insert(campaign.level.into(), Ad { odds, reach: campaign.reach });
        }
        let mut delivered = vec![0.0; campaigns.len() + 1];
        for _ in 0..traffic {
            let visitor = random.next();
            let chosen = select(
                &pool,
                &SelectConfig::default(),
                false,
                |ad: &Ad| visitor < ad.reach,
                &mut || random.next(),
            );
            let index = chosen.map_or(campaigns.len(), |ad| ad.odds.ad_id as usize - 1);
            delivered[index] += 1.0;
        }
        for priority in calculated {
            let record = Past {
                requested: Some(priority.requested),
                delivered: Some(delivered[priority.ad_id as usize - 1]),
                to_be_delivered: Some(priority.to_be_delivered),
                factor: Some(priority.factor),
                traffic_fraction: priority.traffic_fraction,
            };
            past.insert(priority.ad_id, record);
        }
        results.push(delivered);
    }
    results
}

fn average(results: &[Vec<f64>]) -> Vec<f64> {
    (0..results[0].len())
        .map(|i| results.iter().map(|interval| interval[i]).sum::<f64>() / results.len() as f64)
        .collect()
}

#[track_caller]
fn assert_near(actual: f64, expected: f64, tolerance: f64) {
    assert!((actual - expected).abs() <= expected * tolerance, "{actual} instead of {expected}");
}

#[test]
fn campaigns_get_what_they_booked_and_leave_the_rest() {
    let campaigns = [
        Campaign { level: 9, per_interval: 4000.0, reach: 1.0 },
        Campaign { level: 5, per_interval: 4000.0, reach: 1.0 },
        Campaign { level: 5, per_interval: 2000.0, reach: 1.0 },
    ];
    for interval in simulate(&campaigns, 20_000, 6) {
        for (delivered, booked) in interval.iter().zip([4000.0, 4000.0, 2000.0, 10_000.0]) {
            assert_near(*delivered, booked, 0.05);
        }
    }
}

#[test]
fn narrow_targeting_is_made_up_for() {
    // Few visitors may see the second campaign, so its share among those has to be higher.
    for reach in [0.5, 0.25, 0.15] {
        let campaigns = [
            Campaign { level: 5, per_interval: 2000.0, reach: 1.0 },
            Campaign { level: 5, per_interval: 2000.0, reach },
        ];
        let results = simulate(&campaigns, 20_000, 72);
        assert!(results[0][1] < 1200.0, "nothing is known in the first interval");
        let average = average(&results);
        assert_near(average[0], 2000.0, 0.02);
        assert_near(average[1], 2000.0, 0.02);
    }
}

#[test]
fn oversold_zones_favour_higher_levels() {
    let campaigns = [
        Campaign { level: 8, per_interval: 10_000.0, reach: 1.0 },
        Campaign { level: 3, per_interval: 10_000.0, reach: 1.0 },
        Campaign { level: 1, per_interval: 10_000.0, reach: 1.0 },
    ];
    let average = average(&simulate(&campaigns, 16_000, 72));
    assert_near(average[0], 10_000.0, 0.02);
    assert_near(average[1], 6000.0, 0.05);
    assert!(average[2] < 200.0, "{average:?}");
}

#[test]
fn lower_levels_get_what_higher_ones_cannot_use() {
    let campaigns = [
        Campaign { level: 8, per_interval: 20_000.0, reach: 0.5 },
        Campaign { level: 1, per_interval: 10_000.0, reach: 1.0 },
    ];
    let average = average(&simulate(&campaigns, 16_000, 72));
    assert_near(average[0], 8000.0, 0.05);
    assert!(average[1] > 6000.0, "{average:?}");
}
