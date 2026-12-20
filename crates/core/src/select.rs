//! Picks the ad to show from the ads linked to a zone or matched by a direct request.
//!
//! Rules from Revive's `_adSelectInnerLoop`, `_adSelect` and `_setPriorityFromWeights`. Campaign
//! types are tried in a fixed order: override, contract (level 10 down to 1), remnant, eCPM
//! remnant. Contract levels share one probability space, so a lower level only gets what the
//! higher levels left over.
//!
//! Randomness comes in as `random`, which returns uniform values in `[0, 1)`. That keeps every
//! decision reproducible in tests.

use std::collections::HashMap;

use crate::ecpm::RevenueType;

/// Contract levels that may favour higher eCPM when a zone is oversold.
const ECPM_LEVELS: std::ops::RangeInclusive<u8> = 6..=9;

/// Rounding tolerance when a set of priorities is meant to add up to 1.
const EPSILON: f64 = 1e-9;

/// The parts of an ad that decide how often it is chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Odds {
    pub ad_id: i64,
    pub campaign_id: i64,
    pub weight: u32,
    pub campaign_weight: u32,
    /// Share of the zone's impressions, set by the priority engine. Contract campaigns only.
    pub priority: f64,
    /// Correction for past under- or over-delivery, set by the priority engine.
    pub priority_factor: f64,
    pub ecpm: f64,
    pub revenue_type: Option<RevenueType>,
}

pub trait HasOdds {
    fn odds(&self) -> &Odds;
}

/// Ads grouped by campaign type.
#[derive(Debug, Clone, PartialEq)]
pub struct Pool<A> {
    pub override_ads: Vec<A>,
    /// Contract ads by level. Index 0 is level 1, index 9 is level 10.
    pub contract: [Vec<A>; 10],
    pub remnant: Vec<A>,
    pub ecpm: Vec<A>,
}

impl<A> Default for Pool<A> {
    fn default() -> Self {
        Self {
            override_ads: Vec::new(),
            contract: std::array::from_fn(|_| Vec::new()),
            remnant: Vec::new(),
            ecpm: Vec::new(),
        }
    }
}

impl<A> Pool<A> {
    /// Adds an ad under its campaign's priority: -1 override, 0 remnant, -2 eCPM, 1 to 10
    /// contract. Returns false if the priority is none of these.
    pub fn insert(&mut self, campaign_priority: i32, ad: A) -> bool {
        let group = match campaign_priority {
            -1 => &mut self.override_ads,
            0 => &mut self.remnant,
            -2 => &mut self.ecpm,
            1..=10 => &mut self.contract[campaign_priority as usize - 1],
            _ => return false,
        };
        group.push(ad);
        true
    }

    pub fn is_empty(&self) -> bool {
        self.override_ads.is_empty()
            && self.remnant.is_empty()
            && self.ecpm.is_empty()
            && self.contract.iter().all(Vec::is_empty)
    }

    pub fn iter(&self) -> impl Iterator<Item = &A> {
        self.override_ads
            .iter()
            .chain(self.contract.iter().flatten())
            .chain(&self.remnant)
            .chain(&self.ecpm)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectConfig {
    /// Share of requests for which eCPM decides. The rest is a control group chosen by weight, so
    /// that no ad is starved of the traffic its eCPM is measured on. 0 turns eCPM selection off.
    pub ecpm_selection_rate: f64,
    /// Keep the control group even if all competing campaigns are CPM.
    pub control_on_pure_cpm: bool,
}

impl Default for SelectConfig {
    fn default() -> Self {
        Self { ecpm_selection_rate: 0.9, control_on_pure_cpm: true }
    }
}

/// Picks an ad, or none if no ad is eligible or the zone has unsold room.
///
/// `companion` is set when only ads of a campaign already shown on the page are eligible. They are
/// then scaled up to always be shown together with their companion.
pub fn select<'a, A: HasOdds>(
    pool: &'a Pool<A>,
    config: &SelectConfig,
    companion: bool,
    eligible: impl Fn(&A) -> bool,
    random: &mut impl FnMut() -> f64,
) -> Option<&'a A> {
    let filter = |ads: &'a [A]| -> Vec<&'a A> { ads.iter().filter(|ad| eligible(ad)).collect() };

    let ads = filter(&pool.override_ads);
    if let Some(ad) = draw(&ads, &weighted(&ads), random) {
        return Some(ad);
    }

    let mut used = 0.0;
    for level in (1..=10u8).rev() {
        let ads = filter(&pool.contract[usize::from(level) - 1]);
        if ads.is_empty() {
            continue;
        }
        if used >= 1.0 {
            break;
        }
        let total: f64 = ads.iter().map(|ad| share(ad.odds())).sum();
        let priorities = contract(&ads, level, total, 1.0 - used, config, companion, random);
        used += total;
        if let Some(ad) = draw(&ads, &priorities, random) {
            return Some(ad);
        }
    }

    let ads = filter(&pool.remnant);
    if let Some(ad) = draw(&ads, &weighted(&ads), random) {
        return Some(ad);
    }

    let ads = filter(&pool.ecpm);
    let priorities = highest_ecpm(&ads, config, random);
    draw(&ads, &priorities, random)
}

/// How likely each ad is to be picked when all of them are eligible. Override ads are left out:
/// they go before everything else.
pub fn probabilities<'a, A: HasOdds>(
    pool: &'a Pool<A>,
    config: &SelectConfig,
) -> Vec<(&'a A, f64)> {
    // The only random decision before an ad is drawn is whether eCPM decides. A value of 0 says
    // yes whenever that is possible, and one just below 1 says no.
    let given = |value: f64| {
        let random = &mut || value;
        let mut chances = Vec::new();
        // Chance that nothing has been picked so far.
        let mut open = 1.0;
        let mut add = |ads: Vec<&'a A>, priorities: Vec<f64>| {
            let total: f64 = priorities.iter().sum();
            chances.extend(ads.into_iter().zip(priorities.into_iter().map(|p| p * open)));
            open *= (1.0 - total).max(0.0);
        };
        let mut used = 0.0;
        for level in (1..=10u8).rev() {
            let ads: Vec<&A> = pool.contract[usize::from(level) - 1].iter().collect();
            if used >= 1.0 {
                add(ads.clone(), vec![0.0; ads.len()]);
                continue;
            }
            let total: f64 = ads.iter().map(|ad| share(ad.odds())).sum();
            let priorities = contract(&ads, level, total, 1.0 - used, config, false, random);
            used += total;
            add(ads, priorities);
        }
        let ads: Vec<&A> = pool.remnant.iter().collect();
        let priorities = weighted(&ads);
        add(ads, priorities);
        let ads: Vec<&A> = pool.ecpm.iter().collect();
        let priorities = highest_ecpm(&ads, config, random);
        add(ads, priorities);
        chances
    };
    let rate = config.ecpm_selection_rate.clamp(0.0, 1.0);
    let by_ecpm = given(0.0);
    let by_weight = given(1.0 - f64::EPSILON);
    let expected = by_ecpm.into_iter().zip(by_weight);
    expected.map(|((ad, high), (_, low))| (ad, high * rate + low * (1.0 - rate))).collect()
}

fn share(odds: &Odds) -> f64 {
    odds.priority * odds.priority_factor
}

/// Splits 1 between campaigns by campaign weight, and within a campaign by banner weight.
fn weighted<A: HasOdds>(ads: &[&A]) -> Vec<f64> {
    let mut banner_weights: HashMap<i64, u64> = HashMap::new();
    for ad in ads {
        *banner_weights.entry(ad.odds().campaign_id).or_default() += u64::from(ad.odds().weight);
    }
    let raw: Vec<f64> = ads
        .iter()
        .map(|ad| {
            let odds = ad.odds();
            match banner_weights[&odds.campaign_id] {
                0 => 0.0,
                sum => f64::from(odds.campaign_weight) * f64::from(odds.weight) / sum as f64,
            }
        })
        .collect();
    let total: f64 = raw.iter().sum();
    if total <= 0.0 {
        return vec![0.0; ads.len()];
    }
    raw.into_iter().map(|p| p / total).collect()
}

/// Probabilities of the ads of one contract level, given the share of the zone left to it.
fn contract<A: HasOdds>(
    ads: &[&A],
    level: u8,
    total: f64,
    remaining: f64,
    config: &SelectConfig,
    companion: bool,
    random: &mut impl FnMut() -> f64,
) -> Vec<f64> {
    if total <= 0.0 {
        return vec![0.0; ads.len()];
    }
    let mut shares: Vec<f64> = ads.iter().map(|ad| share(ad.odds())).collect();
    let mut scale = 1.0 / remaining;
    if total > remaining || companion {
        scale = 1.0 / total;
        if ECPM_LEVELS.contains(&level) && ecpm_decides(ads, config, random) {
            fill_by_ecpm(ads, &mut shares, remaining);
            scale = 1.0 / remaining;
        }
    }
    for share in &mut shares {
        *share *= scale;
    }
    shares
}

/// Gives the remaining room to the ads with the highest eCPM first. Ads tied at the point where
/// the room runs out share what is left; everything below them gets nothing.
fn fill_by_ecpm<A: HasOdds>(ads: &[&A], shares: &mut [f64], room: f64) {
    let mut order: Vec<usize> = (0..ads.len()).collect();
    order.sort_by(|a, b| ads[*b].odds().ecpm.total_cmp(&ads[*a].odds().ecpm));

    let mut available = room;
    for tied in order.chunk_by(|a, b| ads[*a].odds().ecpm == ads[*b].odds().ecpm) {
        let needed: f64 = tied.iter().map(|i| shares[*i]).sum();
        if needed > available {
            for i in tied {
                shares[*i] *= available / needed;
            }
            available = 0.0;
        } else {
            available -= needed;
        }
    }
}

/// Splits 1 evenly between the ads with the highest eCPM.
fn highest_ecpm<A: HasOdds>(
    ads: &[&A],
    config: &SelectConfig,
    random: &mut impl FnMut() -> f64,
) -> Vec<f64> {
    let top = ads.iter().map(|ad| ad.odds().ecpm).fold(0.0, f64::max);
    // Revive serves no eCPM campaign at all when the selection rate is 0. Weights are used here
    // instead, which is what the control group gets.
    if ads.is_empty() || !ecpm_decides(ads, config, random) || top <= 0.0 {
        return weighted(ads);
    }
    let count = ads.iter().filter(|ad| ad.odds().ecpm == top).count() as f64;
    ads.iter().map(|ad| if ad.odds().ecpm == top { 1.0 / count } else { 0.0 }).collect()
}

/// Whether eCPM decides for this request, or it belongs to the control group.
fn ecpm_decides<A: HasOdds>(
    ads: &[&A],
    config: &SelectConfig,
    random: &mut impl FnMut() -> f64,
) -> bool {
    if config.ecpm_selection_rate <= 0.0 {
        return false;
    }
    let control_group = config.control_on_pure_cpm
        || ads.iter().any(|ad| ad.odds().revenue_type != Some(RevenueType::Cpm));
    !control_group || random() <= config.ecpm_selection_rate
}

fn draw<'a, A>(
    ads: &[&'a A],
    priorities: &[f64],
    random: &mut impl FnMut() -> f64,
) -> Option<&'a A> {
    let total: f64 = priorities.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let point = random();
    let mut high = 0.0;
    let mut last = None;
    for (ad, priority) in ads.iter().zip(priorities) {
        if *priority <= 0.0 {
            continue;
        }
        high += priority;
        last = Some(*ad);
        if point < high {
            return last;
        }
    }
    // Priorities meant to add up to 1 can fall short by a rounding error. Do not lose the
    // impression to it.
    if total >= 1.0 - EPSILON { last } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl HasOdds for Odds {
        fn odds(&self) -> &Odds {
            self
        }
    }

    fn ad(ad_id: i64, campaign_id: i64) -> Odds {
        Odds {
            ad_id,
            campaign_id,
            weight: 1,
            campaign_weight: 1,
            priority: 0.0,
            priority_factor: 1.0,
            ecpm: 0.0,
            revenue_type: Some(RevenueType::Cpm),
        }
    }

    fn contract_ad(ad_id: i64, priority: f64) -> Odds {
        Odds { priority, ..ad(ad_id, ad_id) }
    }

    /// Small deterministic generator, so the measured shares never vary between runs.
    fn generator(mut state: u64) -> impl FnMut() -> f64 {
        move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Share of requests each ad wins. Key 0 is "no ad".
    fn shares(pool: &Pool<Odds>, config: &SelectConfig) -> HashMap<i64, f64> {
        const ROUNDS: u32 = 200_000;
        let mut random = generator(42);
        let mut wins: HashMap<i64, f64> = HashMap::new();
        for _ in 0..ROUNDS {
            let won = select(pool, config, false, |_| true, &mut random).map_or(0, |ad| ad.ad_id);
            *wins.entry(won).or_default() += 1.0 / f64::from(ROUNDS);
        }
        wins
    }

    fn assert_share(shares: &HashMap<i64, f64>, id: i64, expected: f64) {
        let actual = shares.get(&id).copied().unwrap_or(0.0);
        assert!((actual - expected).abs() < 0.005, "ad {id}: got {actual}, want {expected}");
    }

    #[test]
    fn announced_probabilities_are_the_real_ones() {
        let mut pool = Pool::default();
        pool.insert(10, contract_ad(1, 0.3));
        pool.insert(8, contract_ad(2, 0.1));
        pool.insert(8, contract_ad(3, 0.2));
        pool.insert(0, Odds { weight: 3, ..ad(4, 4) });
        pool.insert(0, Odds { campaign_weight: 2, ..ad(5, 5) });
        let mut ecpm_only = Pool::default();
        ecpm_only.insert(5, contract_ad(1, 0.4));
        ecpm_only.insert(-2, Odds { ecpm: 2.0, ..ad(2, 2) });
        ecpm_only.insert(-2, Odds { ecpm: 1.0, ..ad(3, 3) });
        let mut oversold = Pool::default();
        oversold.insert(9, Odds { ecpm: 1.0, ..contract_ad(1, 0.8) });
        oversold.insert(9, Odds { ecpm: 5.0, ..contract_ad(2, 0.7) });
        oversold.insert(3, contract_ad(3, 0.5));
        for pool in [pool, ecpm_only, oversold] {
            for rate in [0.0, 0.9, 1.0] {
                let config = SelectConfig { ecpm_selection_rate: rate, ..Default::default() };
                let measured = shares(&pool, &config);
                let announced = probabilities(&pool, &config);
                assert_eq!(announced.len(), pool.iter().count());
                for (ad, chance) in announced {
                    assert_share(&measured, ad.ad_id, chance);
                }
            }
        }
    }

    #[test]
    fn campaign_types_are_tried_in_order() {
        let mut pool = Pool::default();
        pool.insert(-2, Odds { ecpm: 9.0, ..ad(4, 4) });
        pool.insert(0, ad(3, 3));
        pool.insert(5, contract_ad(2, 1.0));
        pool.insert(-1, ad(1, 1));
        let config = SelectConfig::default();
        for excluded in 0..4 {
            let won = select(&pool, &config, false, |ad| ad.ad_id > excluded, &mut || 0.5);
            assert_eq!(won.unwrap().ad_id, excluded + 1);
        }
        assert_eq!(select(&pool, &config, false, |_| false, &mut || 0.5), None);
    }

    #[test]
    fn unknown_priorities_are_rejected() {
        let mut pool = Pool::default();
        assert!(!pool.insert(11, ad(1, 1)));
        assert!(!pool.insert(-3, ad(1, 1)));
        assert!(pool.is_empty());
    }

    #[test]
    fn a_pool_with_any_kind_of_ad_is_not_empty() {
        for priority in [-1, 0, -2, 1, 10] {
            let mut pool = Pool::default();
            assert!(pool.insert(priority, ad(1, 1)));
            assert!(!pool.is_empty(), "{priority}");
            assert_eq!(pool.iter().count(), 1);
        }
    }

    #[test]
    fn a_zone_filled_by_higher_levels_leaves_nothing_to_lower_ones() {
        // Levels 10 and 9 book the whole zone, up to less than the rounding error of 1, but
        // neither is drawn. Level 8 gets nothing, as if the zone was full.
        let first = 1.0 - 2f64.powi(-26);
        let second = 2f64.powi(-26) * (1.0 - 2e-9);
        assert_eq!(first + second, 1.0);
        let mut pool = Pool::default();
        pool.insert(10, contract_ad(1, first));
        pool.insert(9, contract_ad(2, second));
        pool.insert(8, contract_ad(3, 0.5));
        pool.insert(0, ad(4, 4));
        let won = select(&pool, &SelectConfig::default(), false, |_| true, &mut || 1.0 - 1e-10);
        assert_eq!(won.unwrap().ad_id, 4);
        let chances: HashMap<i64, f64> = probabilities(&pool, &SelectConfig::default())
            .into_iter()
            .map(|(ad, chance)| (ad.ad_id, chance))
            .collect();
        assert_eq!(chances[&3], 0.0);
    }

    #[test]
    fn ecpm_remnant_without_any_ecpm_goes_by_weight() {
        let mut pool = Pool::default();
        pool.insert(-2, Odds { weight: 1, ..ad(1, 1) });
        pool.insert(-2, Odds { weight: 3, ..ad(2, 1) });
        let always = SelectConfig { ecpm_selection_rate: 1.0, ..Default::default() };
        let chances: Vec<(i64, f64)> =
            probabilities(&pool, &always).into_iter().map(|(ad, p)| (ad.ad_id, p)).collect();
        assert_eq!(chances, [(1, 0.25), (2, 0.75)]);
        assert_eq!(select(&pool, &always, false, |_| true, &mut || 0.3).unwrap().ad_id, 2);
    }

    #[test]
    fn ads_without_a_chance_are_passed_over() {
        let mut pool = Pool::default();
        pool.insert(0, Odds { weight: 0, ..ad(1, 1) });
        pool.insert(0, ad(2, 2));
        let won = select(&pool, &SelectConfig::default(), false, |_| true, &mut || 0.0);
        assert_eq!(won.unwrap().ad_id, 2);
    }

    #[test]
    fn remnant_follows_campaign_then_banner_weights() {
        let mut pool = Pool::default();
        pool.insert(0, Odds { weight: 1, campaign_weight: 3, ..ad(1, 1) });
        pool.insert(0, Odds { weight: 2, campaign_weight: 3, ..ad(2, 1) });
        pool.insert(0, Odds { weight: 5, campaign_weight: 1, ..ad(3, 2) });
        let shares = shares(&pool, &SelectConfig::default());
        assert_share(&shares, 1, 0.25);
        assert_share(&shares, 2, 0.50);
        assert_share(&shares, 3, 0.25);
        assert_share(&shares, 0, 0.0);
    }

    #[test]
    fn contract_levels_each_get_their_share_and_remnant_the_rest() {
        let mut pool = Pool::default();
        pool.insert(5, contract_ad(1, 0.4));
        pool.insert(4, contract_ad(2, 0.4));
        pool.insert(0, ad(3, 3));
        let shares = shares(&pool, &SelectConfig::default());
        assert_share(&shares, 1, 0.4);
        assert_share(&shares, 2, 0.4);
        assert_share(&shares, 3, 0.2);
    }

    #[test]
    fn unsold_contract_room_stays_empty_without_remnant_ads() {
        let mut pool = Pool::default();
        pool.insert(5, contract_ad(1, 0.3));
        let shares = shares(&pool, &SelectConfig::default());
        assert_share(&shares, 1, 0.3);
        assert_share(&shares, 0, 0.7);
    }

    #[test]
    fn oversold_levels_starve_lower_levels_only() {
        let mut pool = Pool::default();
        pool.insert(10, contract_ad(1, 0.9));
        pool.insert(10, contract_ad(2, 0.3));
        pool.insert(5, contract_ad(3, 0.5));
        pool.insert(0, ad(4, 4));
        let shares = shares(&pool, &SelectConfig::default());
        assert_share(&shares, 1, 0.75);
        assert_share(&shares, 2, 0.25);
        assert_share(&shares, 3, 0.0);
        assert_share(&shares, 4, 0.0);
    }

    #[test]
    fn priority_factor_corrects_the_share() {
        let mut pool = Pool::default();
        pool.insert(5, Odds { priority_factor: 2.0, ..contract_ad(1, 0.25) });
        assert_share(&shares(&pool, &SelectConfig::default()), 1, 0.5);
    }

    #[test]
    fn ineligible_ads_give_their_room_to_lower_types() {
        let mut pool = Pool::default();
        pool.insert(5, contract_ad(1, 1.0));
        pool.insert(0, ad(2, 2));
        let won = select(&pool, &SelectConfig::default(), false, |ad| ad.ad_id != 1, &mut || 0.0);
        assert_eq!(won.unwrap().ad_id, 2);
    }

    #[test]
    fn oversold_ecpm_levels_prefer_higher_ecpm() {
        let mut pool = Pool::default();
        pool.insert(7, Odds { ecpm: 5.0, ..contract_ad(1, 0.6) });
        pool.insert(7, Odds { ecpm: 1.0, ..contract_ad(2, 0.6) });
        let always = SelectConfig { ecpm_selection_rate: 1.0, ..Default::default() };
        let measured = shares(&pool, &always);
        assert_share(&measured, 1, 0.6);
        assert_share(&measured, 2, 0.4);

        let never = SelectConfig { ecpm_selection_rate: 0.0, ..Default::default() };
        let measured = shares(&pool, &never);
        assert_share(&measured, 1, 0.5);
        assert_share(&measured, 2, 0.5);
    }

    #[test]
    fn levels_outside_six_to_nine_ignore_ecpm() {
        let mut pool = Pool::default();
        pool.insert(5, Odds { ecpm: 5.0, ..contract_ad(1, 0.6) });
        pool.insert(5, Odds { ecpm: 1.0, ..contract_ad(2, 0.6) });
        let always = SelectConfig { ecpm_selection_rate: 1.0, ..Default::default() };
        assert_share(&shares(&pool, &always), 1, 0.5);
    }

    #[test]
    fn ecpm_remnant_serves_the_best_and_a_control_group() {
        let mut pool = Pool::default();
        pool.insert(-2, Odds { ecpm: 2.0, ..ad(1, 1) });
        pool.insert(-2, Odds { ecpm: 1.0, ..ad(2, 2) });
        let shares = shares(&pool, &SelectConfig::default());
        assert_share(&shares, 1, 0.95);
        assert_share(&shares, 2, 0.05);
    }

    #[test]
    fn control_group_can_be_dropped_for_pure_cpm() {
        let mut pool = Pool::default();
        pool.insert(-2, Odds { ecpm: 2.0, ..ad(1, 1) });
        pool.insert(-2, Odds { ecpm: 1.0, ..ad(2, 2) });
        let config = SelectConfig { control_on_pure_cpm: false, ..Default::default() };
        assert_share(&shares(&pool, &config), 1, 1.0);
        pool.insert(-2, Odds { revenue_type: Some(RevenueType::Cpc), ..ad(3, 3) });
        assert_share(&shares(&pool, &config), 1, 0.9 + 0.1 / 3.0);
    }

    #[test]
    fn companions_are_scaled_up_to_always_show() {
        let mut pool = Pool::default();
        pool.insert(5, contract_ad(1, 0.01));
        let config = SelectConfig::default();
        assert!(select(&pool, &config, false, |_| true, &mut || 0.99).is_none());
        assert!(select(&pool, &config, true, |_| true, &mut || 0.99).is_some());
    }

    #[test]
    fn rounding_never_loses_an_impression() {
        let mut pool = Pool::default();
        for id in 1..=7 {
            pool.insert(0, ad(id, id));
        }
        let almost_one = 1.0 - f64::EPSILON / 2.0;
        assert!(
            select(&pool, &SelectConfig::default(), false, |_| true, &mut || almost_one).is_some()
        );
    }

    #[test]
    fn zero_weights_are_never_served() {
        let mut pool = Pool::default();
        pool.insert(0, Odds { weight: 0, ..ad(1, 1) });
        pool.insert(-1, Odds { campaign_weight: 0, ..ad(2, 2) });
        assert!(select(&pool, &SelectConfig::default(), false, |_| true, &mut || 0.0).is_none());
    }
}
