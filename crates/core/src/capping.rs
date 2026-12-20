//! Frequency capping and blocking per viewer.
//!
//! Rules from Revive's `_limitationsIsCapped` (is an item capped?) and
//! `MAX_Delivery_cookie_setCapping` (what does a view change?).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

/// Limits set on a banner, campaign or zone. Zero means "no limit".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapRule {
    /// Views per viewer before the item is capped.
    pub total: u32,
    /// Views per viewer and browser session before the item is capped.
    pub session: u32,
    /// Seconds. Without a cap: minimum time between views. With a cap: time until it resets.
    pub block: u32,
}

impl CapRule {
    pub fn is_set(self) -> bool {
        self.total > 0 || self.session > 0 || self.block > 0
    }
}

/// What a viewer has seen of one kind of item (banners, campaigns or zones), by item id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub total: IndexMap<i64, i64>,
    pub session: IndexMap<i64, i64>,
    /// Unix time of the view that started the current capping or blocking period.
    pub last: IndexMap<i64, i64>,
}

/// Whether the viewer is known to keep cookies. Capping cannot be enforced without them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    /// Sent a viewer cookie, or cookies are turned off in the configuration.
    Known,
    /// Sent no viewer cookie with this request.
    New,
}

pub fn is_capped(
    rule: CapRule,
    id: i64,
    seen: &Seen,
    viewer: Viewer,
    show_without_cookie: bool,
    now: i64,
) -> bool {
    if viewer == Viewer::New && rule.is_set() && !show_without_cookie {
        return true;
    }
    let still_blocked = || {
        let last = seen.last.get(&id).copied().unwrap_or(0);
        now <= last.saturating_add(i64::from(rule.block))
    };
    let reached = |limit: u32, counts: &IndexMap<i64, i64>| {
        limit > 0 && counts.get(&id).is_some_and(|n| *n >= i64::from(limit))
    };
    if reached(rule.total, &seen.total) || reached(rule.session, &seen.session) {
        // Once the block period is over the counters start again, see `record_view`.
        return rule.block == 0 || still_blocked();
    }
    rule.block > 0 && rule.total == 0 && rule.session == 0 && still_blocked()
}

/// What a view does to a counter. Not the new count, so that beacons sent in parallel from one page
/// can be merged afterwards instead of overwriting each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// One more.
    Next,
    /// The first one of a new period. If several say so, the period has that many views.
    Restart,
}

/// Change to a viewer's counters after one view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewUpdate {
    pub total: Option<Count>,
    pub session: Option<Count>,
    pub last: Option<i64>,
}

pub fn record_view(rule: CapRule, id: i64, seen: &Seen, now: i64) -> ViewUpdate {
    let mut restart = false;
    let mut count = |limit: u32, counts: &IndexMap<i64, i64>| {
        if limit == 0 {
            return None;
        }
        Some(match counts.get(&id) {
            None => {
                restart = true;
                Count::Next
            }
            Some(n) if *n >= i64::from(limit) => {
                restart = true;
                Count::Restart
            }
            Some(_) => Count::Next,
        })
    };
    let total = count(rule.total, &seen.total);
    let session = count(rule.session, &seen.session);
    ViewUpdate { total, session, last: (rule.block > 0 || restart).then_some(now) }
}

impl Seen {
    pub fn apply(&mut self, id: i64, update: ViewUpdate) {
        if let Some(count) = update.total {
            add(&mut self.total, id, count);
        }
        if let Some(count) = update.session {
            add(&mut self.session, id, count);
        }
        if let Some(last) = update.last {
            self.last.shift_remove(&id);
            self.last.insert(id, last);
        }
    }
}

/// Moves the item to the end, so that the maps stay ordered by the last view.
fn add(counts: &mut IndexMap<i64, i64>, id: i64, count: Count) {
    let before = counts.shift_remove(&id).filter(|_| count == Count::Next).unwrap_or(0);
    counts.insert(id, before + 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: i64 = 7;
    const NOW: i64 = 1_800_000_000;

    fn capped(rule: CapRule, seen: &Seen, now: i64) -> bool {
        is_capped(rule, ID, seen, Viewer::Known, false, now)
    }

    fn view(rule: CapRule, seen: &mut Seen, now: i64) {
        let update = record_view(rule, ID, seen, now);
        seen.apply(ID, update);
    }

    #[test]
    fn items_without_limits_are_never_capped() {
        let mut seen = Seen::default();
        for i in 0..100 {
            assert!(!capped(CapRule::default(), &seen, NOW + i));
            view(CapRule::default(), &mut seen, NOW + i);
        }
        assert!(!is_capped(CapRule::default(), ID, &seen, Viewer::New, false, NOW));
        assert_eq!(seen, Seen::default());
    }

    #[test]
    fn total_cap_allows_exactly_the_configured_views() {
        let rule = CapRule { total: 3, ..Default::default() };
        let mut seen = Seen::default();
        for i in 0..3 {
            assert!(!capped(rule, &seen, NOW), "view {i}");
            view(rule, &mut seen, NOW);
        }
        assert!(capped(rule, &seen, NOW));
        assert!(capped(rule, &seen, NOW + 10_000_000), "no block period means capped for good");
    }

    #[test]
    fn cap_with_block_restarts_after_the_block_period() {
        let rule = CapRule { total: 2, block: 3600, ..Default::default() };
        let mut seen = Seen::default();
        view(rule, &mut seen, NOW);
        assert!(!capped(rule, &seen, NOW + 1), "block must not apply before the cap is reached");
        view(rule, &mut seen, NOW + 1);
        assert!(capped(rule, &seen, NOW + 2));
        assert!(capped(rule, &seen, NOW + 1 + 3600), "the boundary second is still blocked");
        assert!(!capped(rule, &seen, NOW + 1 + 3601));

        view(rule, &mut seen, NOW + 5000);
        assert_eq!(seen.total[&ID], 1, "counter restarts with the first view after the block");
        assert!(!capped(rule, &seen, NOW + 5001));
    }

    #[test]
    fn session_cap_is_counted_separately() {
        let rule = CapRule { total: 5, session: 1, ..Default::default() };
        let mut seen = Seen::default();
        view(rule, &mut seen, NOW);
        assert!(capped(rule, &seen, NOW));
        seen.session.clear(); // the browser session ended
        assert!(!capped(rule, &seen, NOW));
        assert_eq!(seen.total[&ID], 1);
    }

    #[test]
    fn block_alone_spaces_out_views() {
        let rule = CapRule { block: 60, ..Default::default() };
        let mut seen = Seen::default();
        assert!(!capped(rule, &seen, NOW));
        view(rule, &mut seen, NOW);
        assert!(capped(rule, &seen, NOW + 60));
        assert!(!capped(rule, &seen, NOW + 61));
    }

    #[test]
    fn viewers_without_cookies_count_as_capped_unless_allowed() {
        let rule = CapRule { total: 3, ..Default::default() };
        let seen = Seen::default();
        assert!(is_capped(rule, ID, &seen, Viewer::New, false, NOW));
        assert!(!is_capped(rule, ID, &seen, Viewer::New, true, NOW));
        let session = CapRule { session: 1, ..Default::default() };
        assert!(is_capped(session, ID, &seen, Viewer::New, false, NOW));
        assert!(!is_capped(session, ID, &seen, Viewer::Known, false, NOW));
    }

    #[test]
    fn session_cap_with_block_only_blocks_once_reached() {
        let rule = CapRule { session: 2, block: 3600, ..Default::default() };
        let mut seen = Seen::default();
        view(rule, &mut seen, NOW);
        assert!(!capped(rule, &seen, NOW + 1), "one of two views in the session");
        view(rule, &mut seen, NOW + 1);
        assert!(capped(rule, &seen, NOW + 1 + 3600));
        assert!(!capped(rule, &seen, NOW + 1 + 3601));
    }

    #[test]
    fn parallel_views_of_different_items_do_not_lose_counts() {
        let rule = CapRule { total: 5, ..Default::default() };
        let seen = Seen::default();
        let (a, b) = (record_view(rule, 1, &seen, NOW), record_view(rule, 2, &seen, NOW));
        let mut merged = seen;
        merged.apply(1, a);
        merged.apply(2, b);
        assert_eq!((merged.total[&1], merged.total[&2]), (1, 1));
    }
}
