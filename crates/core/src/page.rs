//! What other tags on the same page have shown, and what that means for the next one.
//!
//! Revive calls this the context (`_adSelectBuildContext`).

use std::collections::BTreeSet;

use crate::model::Ad;

/// Tags on one page pass this on through the browser, so it stays small and is never trusted: it
/// can only narrow down which ads are eligible.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub excluded_ads: BTreeSet<i64>,
    pub excluded_campaigns: BTreeSet<i64>,
    pub excluded_advertisers: BTreeSet<i64>,
    /// Companion campaigns already shown. Other zones prefer them.
    pub companions: BTreeSet<i64>,
}

/// What a tag asks not to repeat on the page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Block {
    pub ad: bool,
    pub campaign: bool,
}

const MAX_ENTRIES: usize = 500;

impl Page {
    /// Notes that an ad was shown. `zone_companions` are the companion campaigns linked to its
    /// zone: once one of them is shown, the others must not appear on the page.
    pub fn shown(&mut self, ad: &Ad, zone_companions: &[i64], block: Block) {
        for campaign in zone_companions {
            if *campaign == ad.campaign_id {
                self.companions.insert(*campaign);
            } else if !self.companions.contains(campaign) {
                self.excluded_campaigns.insert(*campaign);
            }
        }
        if ad.one_campaign_per_page {
            self.excluded_advertisers.insert(ad.advertiser_id);
        }
        if block.ad {
            self.excluded_ads.insert(ad.id);
        }
        if block.campaign {
            self.excluded_campaigns.insert(ad.campaign_id);
        }
    }

    pub fn allows(&self, ad: &Ad) -> bool {
        !self.excluded_ads.contains(&ad.id)
            && !self.excluded_campaigns.contains(&ad.campaign_id)
            && !self.excluded_advertisers.contains(&ad.advertiser_id)
    }

    /// Short form for URLs, such as `b5.c7.a2.p9`.
    pub fn encode(&self) -> String {
        [
            ('b', &self.excluded_ads),
            ('c', &self.excluded_campaigns),
            ('a', &self.excluded_advertisers),
            ('p', &self.companions),
        ]
        .into_iter()
        .flat_map(|(kind, ids)| ids.iter().map(move |id| format!("{kind}{id}")))
        .collect::<Vec<_>>()
        .join(".")
    }

    /// Reads the short form. Anything that is not understood is skipped.
    pub fn decode(value: &str) -> Self {
        let mut page = Self::default();
        for entry in value.split('.').take(MAX_ENTRIES) {
            let mut chars = entry.chars();
            let kind = chars.next();
            let Ok(id) = chars.as_str().parse::<u32>() else { continue };
            let ids = match kind {
                Some('b') => &mut page.excluded_ads,
                Some('c') => &mut page.excluded_campaigns,
                Some('a') => &mut page.excluded_advertisers,
                Some('p') => &mut page.companions,
                _ => continue,
            };
            ids.insert(i64::from(id));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_form_survives_a_round_trip_and_ignores_noise() {
        let page = Page {
            excluded_ads: [5, 3].into(),
            excluded_campaigns: [7].into(),
            excluded_advertisers: [2].into(),
            companions: [9].into(),
        };
        assert_eq!(page.encode(), "b3.b5.c7.a2.p9");
        assert_eq!(Page::decode(&page.encode()), page);
        assert_eq!(Page::decode(""), Page::default());
        assert_eq!(Page::decode("x1.b.b-4.bé.c<script>.p1"), Page::decode("p1"));
    }

    #[test]
    fn companions_shown_before_stay_allowed() {
        let ad = crate::model::test_ad(1, crate::model::Creative::Text);
        let mut page = Page { companions: [30].into(), ..Page::default() };
        page.shown(&ad, &[10, 20, 30], Block::default());
        assert_eq!(page.companions, [10, 30].into());
        assert_eq!(page.excluded_campaigns, [20].into());
    }
}
