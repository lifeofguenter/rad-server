//! Decides what a tag shows: walks through the requested zones and their chains, and picks an ad
//! that is eligible for this viewer and page.
//!
//! Rules from Revive's `MAX_adSelect`, `_adSelectZone`, `_adSelectCommon` and
//! `_adSelectCheckCriteria`.

use std::collections::HashMap;
use std::ops::Deref;
use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::capping::{Seen, Viewer, is_capped};
use crate::model::{AccountState, Ad, Candidate, Creative, FallbackImage, Zone, ZoneKind};
use crate::page::Page;
use crate::request::Part;
use crate::select::{Pool, SelectConfig, select};
use crate::targeting::Facts;

/// Everything that can be delivered.
#[derive(Debug, Default)]
pub struct Catalog {
    pub ads: HashMap<i64, Arc<Ad>>,
    pub zones: HashMap<i64, Arc<Zone>>,
    /// Active ads for requests that name no zone, with the priority of their campaign.
    pub direct: Vec<(i32, Candidate)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeliverConfig {
    pub select: SelectConfig,
    /// Apply caps and delivery rules to ads requested without a zone.
    pub check_direct: bool,
}

impl Default for DeliverConfig {
    fn default() -> Self {
        Self { select: SelectConfig::default(), check_direct: true }
    }
}

/// What the tag can show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Wanted {
    /// Anything that is part of a web page.
    #[default]
    Page,
    /// A plain image.
    Image,
    /// Something for a video player.
    Video,
}

impl Wanted {
    fn accepts(self, creative: &Creative) -> bool {
        match self {
            Self::Page => !matches!(creative, Creative::Video { .. }),
            Self::Image => matches!(creative, Creative::Image(_)),
            Self::Video => matches!(creative, Creative::Video { .. }),
        }
    }
}

/// One viewer asking for an ad.
pub struct Visit<'a> {
    pub now: DateTime<Utc>,
    pub viewer: Viewer,
    pub seen_ads: &'a Seen,
    pub seen_campaigns: &'a Seen,
    pub seen_zones: &'a Seen,
    /// Only read if an ad has delivery rules, so a lazy cell saves the work of collecting them.
    pub facts: &'a dyn Deref<Target = Facts>,
    /// The page uses HTTPS, so insecure creatives cannot be shown.
    pub secure: bool,
    pub wanted: Wanted,
    /// Restricts direct requests to one campaign.
    pub campaign_id: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Choice {
    pub ad: Option<ChosenAd>,
    /// Code of the zones and the ad, to put around whatever is shown.
    pub prepend: String,
    pub append: String,
    /// What to show instead of an ad.
    pub fallback: Option<Fallback>,
    /// Zone to count a blank impression for.
    pub blank_zone: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct ChosenAd {
    pub ad: Arc<Ad>,
    /// The zone that delivered. Not the requested one if that had nothing and is chained.
    pub zone: Option<Arc<Zone>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fallback {
    Image(FallbackImage),
    UnknownZone,
    PausedAccount,
    InactiveAccount,
}

impl Zone {
    /// Companion campaigns linked to this zone.
    pub fn companions(&self) -> Vec<i64> {
        let mut campaigns: Vec<i64> =
            self.pool.iter().filter(|c| c.ad.companion).map(|c| c.ad.campaign_id).collect();
        campaigns.sort_unstable();
        campaigns.dedup();
        campaigns
    }
}

pub fn choose(
    catalog: &Catalog,
    config: &DeliverConfig,
    parts: &[Part],
    visit: &Visit,
    page: &Page,
    random: &mut impl FnMut() -> f64,
) -> Choice {
    let mut choice = Choice::default();
    let mut visited = Vec::new();
    for part in parts {
        choice.fallback = None;
        match part {
            Part::Zone(id) => {
                choice.blank_zone = Some(*id);
                choose_from_zones(
                    catalog,
                    config,
                    *id,
                    visit,
                    page,
                    random,
                    &mut visited,
                    &mut choice,
                );
            }
            Part::Direct(query) => {
                let mut pool = Pool::default();
                for (priority, candidate) in &catalog.direct {
                    let wanted = visit.campaign_id.is_none_or(|id| id == candidate.ad.campaign_id);
                    if wanted && query.matches(&candidate.ad) {
                        pool.insert(*priority, candidate.clone());
                    }
                }
                let ad = choose_from_pool(&pool, config, config.check_direct, visit, page, random);
                choice.ad = ad.map(|ad| ChosenAd { ad, zone: None });
            }
        }
        if let Some(chosen) = &choice.ad {
            choice.prepend.push_str(&chosen.ad.prepend);
            choice.append.insert_str(0, &chosen.ad.append);
            choice.blank_zone = None;
            break;
        }
    }
    choice
}

#[allow(clippy::too_many_arguments)]
fn choose_from_zones(
    catalog: &Catalog,
    config: &DeliverConfig,
    first: i64,
    visit: &Visit,
    page: &Page,
    random: &mut impl FnMut() -> f64,
    visited: &mut Vec<i64>,
    choice: &mut Choice,
) {
    let mut next = Some(first);
    while let Some(id) = next.filter(|id| !visited.contains(id)) {
        visited.push(id);
        let Some(zone) = catalog.zones.get(&id) else {
            if id == first {
                choice.fallback = Some(Fallback::UnknownZone);
                choice.blank_zone = None;
            }
            return;
        };
        let blocked = match zone.account {
            AccountState::Active => None,
            AccountState::Paused => Some(Fallback::PausedAccount),
            AccountState::Inactive => Some(Fallback::InactiveAccount),
        };
        if blocked.is_some() {
            choice.fallback = blocked;
            choice.blank_zone = None;
            return;
        }
        choice.fallback = zone.fallback.clone().map(Fallback::Image);
        // Ads in an email cannot be exchanged once it is sent, so the click has to find the ad
        // of the zone itself.
        next = zone.chain.filter(|_| zone.kind != ZoneKind::Email);

        let now = visit.now.timestamp();
        let show_capped = zone.show_capped_without_cookie;
        if is_capped(zone.cap, id, visit.seen_zones, visit.viewer, show_capped, now) {
            continue;
        }
        let ad = choose_from_pool(&zone.pool, config, true, visit, page, random);
        if ad.is_some() || zone.append_always {
            choice.prepend.push_str(&zone.prepend);
            choice.append.insert_str(0, &zone.append);
        }
        if let Some(ad) = ad {
            choice.ad = Some(ChosenAd { ad, zone: Some(zone.clone()) });
            choice.fallback = None;
            return;
        }
    }
}

fn choose_from_pool(
    pool: &Pool<Candidate>,
    config: &DeliverConfig,
    check_viewer: bool,
    visit: &Visit,
    page: &Page,
    random: &mut impl FnMut() -> f64,
) -> Option<Arc<Ad>> {
    let eligible = |candidate: &Candidate| {
        fits(candidate, visit, page) && (!check_viewer || allows_viewer(&candidate.ad, visit))
    };
    let companion = (!page.companions.is_empty())
        .then(|| {
            let eligible = |candidate: &Candidate| {
                page.companions.contains(&candidate.ad.campaign_id) && eligible(candidate)
            };
            select(pool, &config.select, true, eligible, random)
        })
        .flatten();
    companion
        .or_else(|| select(pool, &config.select, false, eligible, random))
        .map(|candidate| candidate.ad.clone())
}

fn fits(candidate: &Candidate, visit: &Visit, page: &Page) -> bool {
    let ad = &candidate.ad;
    ad.ends_at.is_none_or(|end| visit.now <= end)
        && page.allows(ad)
        && visit.wanted.accepts(&ad.creative)
        && !(visit.secure && candidate.insecure)
}

fn allows_viewer(ad: &Ad, visit: &Visit) -> bool {
    let now = visit.now.timestamp();
    let capped = |rule, id, seen| {
        is_capped(rule, id, seen, visit.viewer, ad.show_capped_without_cookie, now)
    };
    !capped(ad.cap, ad.id, visit.seen_ads)
        && !capped(ad.campaign_cap, ad.campaign_id, visit.seen_campaigns)
        && (ad.targeting.is_empty() || ad.targeting.matches(visit.facts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capping::CapRule;
    use crate::model::{ImageSource, test_ad};
    use crate::page::Block;
    use crate::request::{normalise_keywords, parse};
    use crate::select::Odds;
    use crate::targeting::{Rule, Targeting};

    const NOW: i64 = 1_800_000_000;

    fn image() -> Creative {
        Creative::Image(ImageSource::File("a.png".into()))
    }

    fn candidate(ad: Ad) -> Candidate {
        let odds = Odds {
            ad_id: ad.id,
            campaign_id: ad.campaign_id,
            weight: 1,
            campaign_weight: 1,
            priority: 1.0,
            priority_factor: 1.0,
            ecpm: 0.0,
            revenue_type: None,
        };
        Candidate::new(Arc::new(ad), odds)
    }

    fn zone(id: i64, ads: Vec<Ad>) -> Zone {
        let mut pool = Pool::default();
        for ad in ads {
            pool.insert(0, candidate(ad));
        }
        Zone {
            id,
            website_id: 1,
            kind: ZoneKind::Banner,
            account: AccountState::Active,
            width: None,
            height: None,
            cap: CapRule::default(),
            show_capped_without_cookie: false,
            chain: None,
            prepend: format!("<{id}>"),
            append: format!("</{id}>"),
            append_always: false,
            fallback: None,
            pool,
        }
    }

    fn catalog(zones: Vec<Zone>) -> Catalog {
        let zones = zones.into_iter().map(|zone| (zone.id, Arc::new(zone))).collect();
        Catalog { zones, ..Catalog::default() }
    }

    struct Given {
        viewer: Viewer,
        seen_ads: Seen,
        seen_campaigns: Seen,
        seen_zones: Seen,
        facts: Facts,
        secure: bool,
        wanted: Wanted,
        page: Page,
        config: DeliverConfig,
    }

    impl Default for Given {
        fn default() -> Self {
            Self {
                viewer: Viewer::Known,
                seen_ads: Seen::default(),
                seen_campaigns: Seen::default(),
                seen_zones: Seen::default(),
                facts: Facts::default(),
                secure: false,
                wanted: Wanted::Page,
                page: Page::default(),
                config: DeliverConfig::default(),
            }
        }
    }

    impl Given {
        fn choose(&self, catalog: &Catalog, what: &str) -> Choice {
            let visit = Visit {
                now: DateTime::from_timestamp(NOW, 0).unwrap(),
                viewer: self.viewer,
                seen_ads: &self.seen_ads,
                seen_campaigns: &self.seen_campaigns,
                seen_zones: &self.seen_zones,
                facts: &&self.facts,
                secure: self.secure,
                wanted: self.wanted,
                campaign_id: None,
            };
            choose(catalog, &self.config, &parse(what), &visit, &self.page, &mut || 0.0)
        }

        fn ad(&self, catalog: &Catalog, what: &str) -> Option<i64> {
            self.choose(catalog, what).ad.map(|chosen| chosen.ad.id)
        }
    }

    fn seen(id: i64, views: i64) -> Seen {
        Seen { total: [(id, views)].into(), ..Seen::default() }
    }

    const ONCE: CapRule = CapRule { total: 1, session: 0, block: 0 };

    #[test]
    fn a_zone_wraps_its_ad() {
        let ad = Ad { prepend: "[".into(), append: "]".into(), ..test_ad(1, image()) };
        let choice = Given::default().choose(&catalog(vec![zone(5, vec![ad])]), "zone:5");
        assert_eq!(choice.ad.unwrap().zone.unwrap().id, 5);
        assert_eq!((choice.prepend.as_str(), choice.append.as_str()), ("<5>[", "]</5>"));
        assert_eq!((choice.blank_zone, choice.fallback), (None, None));
    }

    #[test]
    fn an_empty_zone_counts_as_blank_and_shows_its_fallback() {
        let fallback = FallbackImage { image_url: "i".into(), click_url: "c".into() };
        let empty = Zone { fallback: Some(fallback.clone()), ..zone(5, vec![]) };
        let choice = Given::default().choose(&catalog(vec![empty]), "zone:5");
        assert!(choice.ad.is_none());
        assert_eq!(choice.blank_zone, Some(5));
        assert_eq!(choice.fallback, Some(Fallback::Image(fallback)));
        assert_eq!(choice.prepend, "", "zone code is only shown with an ad");
    }

    #[test]
    fn unknown_zones_and_disabled_accounts_show_nothing_and_count_nothing() {
        let state = |account| {
            let zone = Zone { account, ..zone(5, vec![test_ad(1, image())]) };
            let choice = Given::default().choose(&catalog(vec![zone]), "zone:5");
            assert!(choice.ad.is_none());
            assert_eq!(choice.blank_zone, None);
            choice.fallback
        };
        assert_eq!(state(AccountState::Paused), Some(Fallback::PausedAccount));
        assert_eq!(state(AccountState::Inactive), Some(Fallback::InactiveAccount));

        let choice = Given::default().choose(&Catalog::default(), "zone:5");
        assert_eq!((choice.fallback, choice.blank_zone), (Some(Fallback::UnknownZone), None));
    }

    #[test]
    fn chains_are_followed_once_and_keep_forced_code() {
        let first = Zone { chain: Some(6), append_always: true, ..zone(5, vec![]) };
        let second = Zone { chain: Some(7), ..zone(6, vec![]) };
        let third = zone(7, vec![test_ad(1, image())]);
        let choice = Given::default().choose(&catalog(vec![first, second, third]), "zone:5");
        assert_eq!(choice.ad.unwrap().zone.unwrap().id, 7);
        assert_eq!((choice.prepend.as_str(), choice.append.as_str()), ("<5><7>", "</7></5>"));

        let loops = catalog(vec![
            Zone { chain: Some(6), ..zone(5, vec![]) },
            Zone { chain: Some(5), ..zone(6, vec![]) },
        ]);
        let choice = Given::default().choose(&loops, "zone:5");
        assert!(choice.ad.is_none());
        assert_eq!(choice.blank_zone, Some(5), "the requested zone stays responsible");

        let email = Zone { kind: ZoneKind::Email, chain: Some(7), ..zone(5, vec![]) };
        let zones = catalog(vec![email, zone(7, vec![test_ad(1, image())])]);
        assert_eq!(Given::default().ad(&zones, "zone:5"), None);
    }

    #[test]
    fn a_chain_to_a_deleted_zone_leaves_the_requested_zone_responsible() {
        let fallback = FallbackImage { image_url: "i".into(), click_url: "c".into() };
        let first = Zone { chain: Some(9), fallback: Some(fallback.clone()), ..zone(5, vec![]) };
        let choice = Given::default().choose(&catalog(vec![first]), "zone:5");
        assert!(choice.ad.is_none());
        assert_eq!(choice.blank_zone, Some(5));
        assert_eq!(choice.fallback, Some(Fallback::Image(fallback)));
    }

    #[test]
    fn direct_requests_can_be_limited_to_one_campaign() {
        let direct = vec![(0, candidate(test_ad(1, image()))), (0, candidate(test_ad(2, image())))];
        let catalog = Catalog { direct, ..Catalog::default() };
        let given = Given::default();
        let in_campaign = |campaign_id| {
            let visit = Visit {
                now: DateTime::from_timestamp(NOW, 0).unwrap(),
                viewer: given.viewer,
                seen_ads: &given.seen_ads,
                seen_campaigns: &given.seen_campaigns,
                seen_zones: &given.seen_zones,
                facts: &&given.facts,
                secure: false,
                wanted: Wanted::Page,
                campaign_id,
            };
            let parts = parse("468x60");
            let choice = choose(&catalog, &given.config, &parts, &visit, &given.page, &mut || 0.0);
            choice.ad.map(|chosen| chosen.ad.id)
        };
        assert_eq!(in_campaign(None), Some(1));
        assert_eq!(in_campaign(Some(20)), Some(2));
        assert_eq!(in_campaign(Some(30)), None);
    }

    #[test]
    fn a_capped_zone_passes_on_to_its_chain_without_its_code() {
        let capped = Zone {
            cap: ONCE,
            chain: Some(6),
            append_always: true,
            ..zone(5, vec![test_ad(1, image())])
        };
        let zones = catalog(vec![capped, zone(6, vec![test_ad(2, image())])]);
        assert_eq!(Given::default().ad(&zones, "zone:5"), Some(1));

        let given = Given { seen_zones: seen(5, 1), ..Given::default() };
        let choice = given.choose(&zones, "zone:5");
        assert_eq!(choice.ad.unwrap().ad.id, 2);
        assert_eq!(choice.prepend, "<6>");
    }

    #[test]
    fn alternatives_are_tried_in_order() {
        let zones = catalog(vec![zone(5, vec![]), zone(6, vec![test_ad(2, image())])]);
        assert_eq!(Given::default().ad(&zones, "zone:5|zone:6"), Some(2));
        assert_eq!(Given::default().ad(&zones, "zone:9|zone:6"), Some(2));
        assert_eq!(Given::default().ad(&zones, ""), None);
    }

    #[test]
    fn capped_ads_and_campaigns_are_not_shown_again() {
        let zones = |ad: Ad| catalog(vec![zone(5, vec![ad])]);
        let capped_ad = zones(Ad { cap: ONCE, ..test_ad(1, image()) });
        let capped_campaign = zones(Ad { campaign_cap: ONCE, ..test_ad(1, image()) });
        for catalog in [&capped_ad, &capped_campaign] {
            assert_eq!(Given::default().ad(catalog, "zone:5"), Some(1));
            let unknown = Given { viewer: Viewer::New, ..Given::default() };
            assert_eq!(unknown.ad(catalog, "zone:5"), None);
        }
        let given = Given { seen_ads: seen(1, 1), ..Given::default() };
        assert_eq!(given.ad(&capped_ad, "zone:5"), None);
        assert_eq!(given.ad(&capped_campaign, "zone:5"), Some(1));
        let given = Given { seen_campaigns: seen(10, 1), ..Given::default() };
        assert_eq!(given.ad(&capped_campaign, "zone:5"), None);
    }

    #[test]
    fn ended_campaigns_stop_before_maintenance_runs() {
        let ending = |offset| {
            let ends_at = DateTime::from_timestamp(NOW + offset, 0);
            let ad = Ad { ends_at, ..test_ad(1, image()) };
            Given::default().ad(&catalog(vec![zone(5, vec![ad])]), "zone:5")
        };
        assert_eq!(ending(0), Some(1));
        assert_eq!(ending(-1), None);
    }

    #[test]
    fn delivery_rules_decide_who_sees_an_ad() {
        let rules: Vec<Rule> = serde_json::from_value(serde_json::json!([
            {"logical": "and", "type": "source", "op": "is", "value": "news"}
        ]))
        .unwrap();
        let targeting = Arc::new(Targeting::new(&rules, |_| None).unwrap());
        let ad = Ad { targeting, ..test_ad(1, image()) };
        let zones = catalog(vec![zone(5, vec![ad.clone()])]);
        assert_eq!(Given::default().ad(&zones, "zone:5"), None);
        let facts = Facts { source: "news".into(), ..Facts::default() };
        assert_eq!(Given { facts, ..Given::default() }.ad(&zones, "zone:5"), Some(1));

        let direct = Catalog { direct: vec![(0, candidate(ad))], ..Catalog::default() };
        assert_eq!(Given::default().ad(&direct, "bannerid:1"), None);
        let config = DeliverConfig { check_direct: false, ..DeliverConfig::default() };
        assert_eq!(Given { config, ..Given::default() }.ad(&direct, "bannerid:1"), Some(1));
    }

    #[test]
    fn creatives_must_suit_the_tag_and_the_page() {
        let html = Creative::Html("<img src='http://x/'>".into());
        let zones = catalog(vec![zone(5, vec![test_ad(1, html)])]);
        assert_eq!(Given::default().ad(&zones, "zone:5"), Some(1));
        assert_eq!(Given { secure: true, ..Given::default() }.ad(&zones, "zone:5"), None);
        assert_eq!(Given { wanted: Wanted::Image, ..Given::default() }.ad(&zones, "zone:5"), None);

        let video = Creative::Video {
            video: Box::default(),
            video_file: String::new(),
            file: String::new(),
            html: String::new(),
        };
        let zones = catalog(vec![zone(5, vec![test_ad(2, video), test_ad(1, image())])]);
        assert_eq!(
            Given { wanted: Wanted::Video, ..Given::default() }.ad(&zones, "zone:5"),
            Some(2)
        );
        assert_eq!(Given::default().ad(&zones, "zone:5"), Some(1), "pages show no videos");
    }

    #[test]
    fn companions_are_preferred_and_exclude_each_other() {
        let companion = |id| Ad { companion: true, ..test_ad(id, image()) };
        let zones = catalog(vec![
            zone(5, vec![companion(1), companion(2)]),
            zone(6, vec![companion(2), companion(1)]),
            zone(7, vec![companion(2)]),
        ]);
        let mut page = Page::default();
        let first = Given::default().choose(&zones, "zone:5").ad.unwrap();
        assert_eq!(first.ad.id, 1);
        page.shown(&first.ad, &first.zone.unwrap().companions(), Block::default());

        let given = Given { page, ..Given::default() };
        assert_eq!(given.ad(&zones, "zone:6"), Some(1));
        assert_eq!(given.ad(&zones, "zone:7"), None);
    }

    #[test]
    fn a_page_can_rule_out_repeats() {
        let ad = Ad { one_campaign_per_page: true, ..test_ad(1, image()) };
        let sibling = Ad { advertiser_id: ad.advertiser_id, ..test_ad(2, image()) };
        let zones = catalog(vec![zone(5, vec![ad.clone(), sibling])]);

        let after = |ad: &Ad, block| {
            let mut page = Page::default();
            page.shown(ad, &[], block);
            Given { page, ..Given::default() }.ad(&zones, "zone:5")
        };
        assert_eq!(after(&ad, Block::default()), None);
        let relaxed = Ad { one_campaign_per_page: false, ..ad };
        assert_eq!(after(&relaxed, Block::default()), Some(1));
        assert_eq!(after(&relaxed, Block { ad: true, campaign: false }), Some(2));
        assert_eq!(after(&relaxed, Block { ad: false, campaign: true }), Some(2));
    }

    #[test]
    fn direct_requests_find_ads_by_id_size_and_keyword() {
        let ad = |id, width, keywords: &str| Ad {
            width,
            format: "png".into(),
            keywords: normalise_keywords(keywords),
            ..test_ad(id, image())
        };
        let text = Ad { keywords: normalise_keywords("Global"), ..test_ad(4, Creative::Text) };
        let ads = [ad(1, 468, "sports, cars"), ad(2, 728, "sports"), ad(3, 300, "art"), text];
        let direct = ads.into_iter().map(|ad| (0, candidate(ad))).collect();
        let catalog = Catalog { direct, ..Catalog::default() };
        let find = |what| Given::default().ad(&catalog, what);

        assert_eq!(find("bannerid:2"), Some(2));
        assert_eq!(find("3"), Some(3));
        assert_eq!(find("campaignid:30"), Some(3));
        assert_eq!(find("728x60"), Some(2));
        assert_eq!(find("width:500-,+format:png"), Some(2));
        assert_eq!(find("width:-400"), Some(3));
        assert_eq!(find("textad"), Some(4));
        assert_eq!(find("html"), None);

        assert_eq!(find("SPORTS,-cars"), Some(2));
        assert_eq!(find("sport"), Some(4), "only whole words count, then global ads");
        assert_eq!(find("sport|art"), Some(3));
        assert_eq!(find("sports/cars"), Some(1));
        assert_eq!(find("art/cars@468x60|bannerid:9"), None);
        assert_eq!(find("width:abc"), Some(4));
    }
}
