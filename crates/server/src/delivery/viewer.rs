//! What a viewer has seen and clicked, kept in cookies.
//!
//! Tags read the state and write it back in a compact form. Beacons of one page run in parallel,
//! so each adds a small cookie of its own with the change it makes, which the next tag merges.
//! Same approach as Revive's `_MAXCAP[…]` cookies.

use std::collections::HashMap;

use axum::http::HeaderMap;
use axum::http::header::{COOKIE, SET_COOKIE};
use cookie::{Cookie, SameSite, time::Duration};
use indexmap::IndexMap;
use reoxide_core::capping::{CapRule, Count, Seen, Viewer, record_view};
use reoxide_core::model::{Ad, Zone};

use crate::settings::Cookies;

const ID: &str = "reoxide_id";
/// These are followed by the kind of entry. Each kind has a cookie of its own, as in Revive, so
/// that a hundred views cannot push out the one click that leads to a conversion.
const TOTALS: &str = "reoxide_t";
const SESSION: &str = "reoxide_s";
const RECENT: &str = "reoxide_r";
/// All of them together are never larger than so many full ones, as proxies refuse long headers.
const FULL_COOKIES: usize = 3;
const CHANGE: &str = "reoxide_d";
const SESSION_CHANGE: &str = "reoxide_e";
const IMAGE: &str = "reoxide_n_";

/// Time and zone of a view or click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub at: i64,
    pub zone_id: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub ads: Seen,
    pub campaigns: Seen,
    pub zones: Seen,
    /// Last view and click of ads that can lead to a conversion.
    pub views: IndexMap<i64, Action>,
    pub clicks: IndexMap<i64, Action>,
    /// Last counted click, for ads whose clicks are counted once per period.
    pub counted_clicks: IndexMap<i64, i64>,
}

/// One entry in a cookie: `{kind}{id}_{value}` with an optional third part.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Entry {
    kind: char,
    id: i64,
    value: i64,
    zone_id: Option<i64>,
}

/// A change made by one beacon.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Change {
    totals: Vec<Entry>,
    session: Vec<Entry>,
    recent: Vec<Entry>,
}

/// Value of a counter's entry in a change: one more view, or the first one of a new period.
const NEXT: i64 = 1;
const RESTART: i64 = 0;

#[derive(Debug, Clone)]
pub struct ViewerCookies {
    pub state: State,
    pub viewer: Viewer,
    /// The state differs from the cookies and has to be written back.
    pub changed: bool,
    id: Option<String>,
    /// The state as the browser has it, by name of the cookie.
    stored: HashMap<String, String>,
    /// Names of the cookies whose changes are part of the state.
    merged: Vec<String>,
    images: Vec<(String, String)>,
}

impl ViewerCookies {
    pub fn read(headers: &HeaderMap, config: &Cookies) -> Self {
        let mut cookies = Self {
            state: State::default(),
            viewer: Viewer::Known,
            changed: false,
            id: None,
            stored: HashMap::new(),
            merged: Vec::new(),
            images: Vec::new(),
        };
        if !config.enabled {
            return cookies;
        }
        let pairs: Vec<(&str, &str)> = headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|header| header.to_str().ok())
            .flat_map(|header| header.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter(|(name, _)| name.starts_with("reoxide_"))
            .collect();
        type Apply = fn(&mut State, Entry);
        let state: [(&str, Apply); 3] = [
            (TOTALS, State::set_total),
            (SESSION, State::set_session),
            (RECENT, State::set_recent),
        ];
        for (name, value) in &pairs {
            if *name == ID {
                cookies.id = Some((*value).to_owned());
            } else if let Some(name) = name.strip_prefix(IMAGE) {
                cookies.images.push((name.to_owned(), (*value).to_owned()));
            } else if let Some((_, apply)) = state.iter().find(|(kind, _)| name.starts_with(kind)) {
                cookies.state.set(value, *apply);
                cookies.stored.insert((*name).to_owned(), (*value).to_owned());
            }
        }
        // Changes come last, whatever order the browser sends the cookies in.
        let changes: Vec<Changed> = pairs
            .iter()
            .filter_map(|(name, value)| {
                let (lasting, suffix) = match name.strip_prefix(CHANGE) {
                    Some(suffix) => (true, suffix),
                    None => (false, name.strip_prefix(SESSION_CHANGE)?),
                };
                let entries = value.split('.').filter_map(Entry::decode).collect();
                cookies.merged.push((*name).to_owned());
                Some(Changed { lasting, suffix, entries })
            })
            .collect();
        cookies.state.merge(&changes);
        cookies.viewer = if cookies.id.is_some() { Viewer::Known } else { Viewer::New };
        cookies
    }

    /// The ad and zone an image tag has shown under this name.
    pub fn image(&self, name: &str) -> Option<(i64, i64)> {
        let (_, value) = self.images.iter().find(|(image, _)| image == name)?;
        let (ad_id, zone_id) = value.split_once('_')?;
        Some((ad_id.parse().ok()?, zone_id.parse().ok()?))
    }

    pub fn needs_merge(&self) -> bool {
        !self.merged.is_empty()
    }
}

/// The change of one beacon, as a cookie brings it back.
struct Changed<'a> {
    /// Totals and times, or else the counts of the session.
    lasting: bool,
    /// What the cookies of one change have in common.
    suffix: &'a str,
    entries: Vec<Entry>,
}

impl State {
    /// Adds the views of changes that were not merged yet. A period of a cap starts with the first
    /// view that starts it again: views of changes before it belong to the period before, and
    /// those at the same time or later count, also those of beacons that started it at once.
    fn merge(&mut self, changes: &[Changed]) {
        // A change remembers when its view was, for caps with a waiting time, and only those start
        // again. A view without a time therefore counts.
        let mut times = HashMap::new();
        for change in changes.iter().filter(|change| change.lasting) {
            for entry in change.entries.iter().filter(|entry| entry.kind.is_ascii_lowercase()) {
                times.insert((change.suffix, entry.kind, entry.id), entry.value);
            }
        }
        let mut views = Vec::new();
        for change in changes {
            for entry in &change.entries {
                if change.lasting && !entry.kind.is_ascii_uppercase() {
                    self.set_recent(*entry);
                    continue;
                }
                let kind = entry.kind.to_ascii_lowercase();
                let key = (change.lasting, kind, entry.id);
                let time = times.get(&(change.suffix, kind, entry.id)).copied();
                views.push((key, entry.value == RESTART, time));
            }
        }
        let mut starts: HashMap<(bool, char, i64), i64> = HashMap::new();
        for (key, _, time) in views.iter().filter(|(_, restarts, _)| *restarts) {
            let time = time.unwrap_or(i64::MIN);
            starts.entry(*key).and_modify(|start| *start = time.min(*start)).or_insert(time);
        }
        for key in starts.keys() {
            self.count(*key, |_| 0);
        }
        for (key, _, time) in views {
            let start = starts.get(&key).copied();
            if start.is_none_or(|start| time.is_none_or(|time| time >= start)) {
                self.count(key, |count| count.saturating_add(1));
            }
        }
    }

    /// Changes a total or a count of the session, and moves it to the end as the latest.
    fn count(&mut self, (total, kind, id): (bool, char, i64), change: impl FnOnce(i64) -> i64) {
        if let Some(seen) = self.seen(kind) {
            let counts = if total { &mut seen.total } else { &mut seen.session };
            let count = counts.shift_remove(&id).unwrap_or(0);
            counts.insert(id, change(count));
        }
    }

    fn set(&mut self, value: &str, apply: fn(&mut Self, Entry)) {
        value.split('.').filter_map(Entry::decode).for_each(|entry| apply(self, entry));
    }

    fn seen(&mut self, kind: char) -> Option<&mut Seen> {
        match kind {
            'a' => Some(&mut self.ads),
            'c' => Some(&mut self.campaigns),
            'z' => Some(&mut self.zones),
            _ => None,
        }
    }

    fn set_total(&mut self, entry: Entry) {
        if let Some(seen) = self.seen(entry.kind) {
            seen.total.insert(entry.id, entry.value);
        }
    }

    fn set_session(&mut self, entry: Entry) {
        if let Some(seen) = self.seen(entry.kind) {
            seen.session.insert(entry.id, entry.value);
        }
    }

    fn set_recent(&mut self, entry: Entry) {
        let Entry { kind, id, value, zone_id } = entry;
        // Beacons may arrive out of order; the latest action counts.
        let keep_latest = |map: &mut IndexMap<i64, i64>| {
            let before = map.shift_remove(&id).unwrap_or(0);
            map.insert(id, before.max(value));
        };
        match kind {
            'v' | 'k' => {
                let map = if kind == 'v' { &mut self.views } else { &mut self.clicks };
                let before = map.shift_remove(&id);
                let action = Action { at: value, zone_id: zone_id.unwrap_or(0) };
                let latest = before.filter(|before| before.at > action.at).unwrap_or(action);
                map.insert(id, latest);
            }
            'b' => keep_latest(&mut self.counted_clicks),
            _ => {
                if let Some(seen) = self.seen(kind) {
                    keep_latest(&mut seen.last);
                }
            }
        }
    }

    /// Entries of every cookie: what it remembers, the kind, and the oldest entry first.
    fn entries(&self) -> Vec<(&'static str, char, Vec<Entry>)> {
        let plain = |kind: char, map: &IndexMap<i64, i64>| -> Vec<Entry> {
            map.iter().map(|(id, value)| Entry::new(kind, *id, *value)).collect()
        };
        let actions = |kind: char, map: &IndexMap<i64, Action>| -> Vec<Entry> {
            map.iter()
                .map(|(id, action)| Entry {
                    zone_id: Some(action.zone_id),
                    ..Entry::new(kind, *id, action.at)
                })
                .collect()
        };
        let latest_last = |mut entries: Vec<Entry>| {
            entries.sort_by_key(|entry| entry.value);
            entries
        };
        let mut cookies = vec![
            (RECENT, 'v', latest_last(actions('v', &self.views))),
            (RECENT, 'k', latest_last(actions('k', &self.clicks))),
            (RECENT, 'b', latest_last(plain('b', &self.counted_clicks))),
        ];
        for (kind, seen) in [('a', &self.ads), ('c', &self.campaigns), ('z', &self.zones)] {
            // Counts have no time, but the latest is the last one in the map.
            cookies.push((TOTALS, kind, plain(kind, &seen.total)));
            cookies.push((SESSION, kind, plain(kind, &seen.session)));
            cookies.push((RECENT, kind, latest_last(plain(kind, &seen.last))));
        }
        cookies
    }

    /// Adds the views of a change made in this request, so that the next ad of the page sees them.
    /// Every entry stands for one view, and one that starts a new period is its first.
    pub fn apply(&mut self, change: &Change) {
        let totals = change.totals.iter().map(|entry| (true, entry));
        for (total, entry) in totals.chain(change.session.iter().map(|entry| (false, entry))) {
            // Totals are written in upper case in a change, which also holds recent actions.
            let key = (total, entry.kind.to_ascii_lowercase(), entry.id);
            let restarts = entry.value == RESTART;
            self.count(key, |count| if restarts { 1 } else { count.saturating_add(1) });
        }
        change.recent.iter().for_each(|entry| self.set_recent(*entry));
    }
}

impl Entry {
    fn new(kind: char, id: i64, value: i64) -> Self {
        Self { kind, id, value, zone_id: None }
    }

    fn encode(&self) -> String {
        let Self { kind, id, value, zone_id } = self;
        match zone_id {
            Some(zone_id) => format!("{kind}{id}_{value}_{zone_id}"),
            None => format!("{kind}{id}_{value}"),
        }
    }

    fn decode(entry: &str) -> Option<Self> {
        let mut chars = entry.chars();
        let kind = chars.next()?;
        let mut parts = chars.as_str().split('_');
        let id = parts.next()?.parse().ok().filter(|id| *id > 0)?;
        let value = parts.next()?.parse().ok()?;
        let zone_id = match parts.next() {
            Some(zone_id) => Some(zone_id.parse().ok()?),
            None => None,
        };
        Some(Self { kind, id, value, zone_id })
    }
}

impl Change {
    /// A view of an ad, as far as it matters for caps and conversions.
    pub fn view(state: &State, ad: &Ad, zone: Option<&Zone>, now: i64) -> Self {
        let mut change = Self::default();
        change.cap('a', ad.cap, ad.id, &state.ads, now);
        change.cap('c', ad.campaign_cap, ad.campaign_id, &state.campaigns, now);
        if let Some(zone) = zone {
            change.cap('z', zone.cap, zone.id, &state.zones, now);
        }
        if ad.view_window > 0 {
            change.action('v', ad.id, zone, now);
        }
        change
    }

    pub fn click(ad: &Ad, zone_id: i64, block_seconds: u32, now: i64) -> Self {
        let mut change = Self::default();
        if ad.click_window > 0 {
            change.recent.push(Entry { zone_id: Some(zone_id), ..Entry::new('k', ad.id, now) });
        }
        if block_seconds > 0 {
            change.recent.push(Entry::new('b', ad.id, now));
        }
        change
    }

    fn action(&mut self, kind: char, ad_id: i64, zone: Option<&Zone>, now: i64) {
        let zone_id = Some(zone.map_or(0, |zone| zone.id));
        self.recent.push(Entry { zone_id, ..Entry::new(kind, ad_id, now) });
    }

    fn cap(&mut self, kind: char, rule: CapRule, id: i64, seen: &Seen, now: i64) {
        let update = record_view(rule, id, seen, now);
        let entry = |kind: char, count: Count| {
            let value = if count == Count::Restart { RESTART } else { NEXT };
            Entry::new(kind, id, value)
        };
        self.totals.extend(update.total.map(|count| entry(kind.to_ascii_uppercase(), count)));
        self.session.extend(update.session.map(|count| entry(kind, count)));
        self.recent.extend(update.last.map(|last| Entry::new(kind, id, last)));
    }
}

/// Writes cookies to a response.
pub struct CookieWriter<'a> {
    pub headers: &'a mut HeaderMap,
    pub config: &'a Cookies,
    pub secure: bool,
}

impl CookieWriter<'_> {
    /// Marks the viewer as one who keeps cookies.
    pub fn identify(&mut self, viewer: &ViewerCookies, own_id: bool) {
        if viewer.id.is_none() {
            let id = if own_id { uuid::Uuid::new_v4().simple().to_string() } else { "1".into() };
            self.set(ID, &id, Some(self.config.lifetime_seconds));
        }
    }

    /// Writes what is new in the state and removes the changes that are now part of it.
    pub fn state(&mut self, viewer: &ViewerCookies) {
        let cookies = viewer.state.entries();
        let sizes = cookies.iter().map(|(.., entries)| pack(entries, usize::MAX).len()).collect();
        let max_size = self.config.max_size;
        let max_size = fair_share(sizes, FULL_COOKIES * max_size).min(max_size);
        for (what, kind, entries) in cookies {
            let name = format!("{what}{kind}");
            let value = pack(&entries, max_size);
            if !value.is_empty() && viewer.stored.get(&name) != Some(&value) {
                let lifetime = (what != SESSION).then_some(self.config.lifetime_seconds);
                self.set(&name, &value, lifetime);
            }
        }
        for name in &viewer.merged {
            self.set(name, "", Some(0));
        }
    }

    pub fn change(&mut self, change: &Change) {
        let suffix = format!("{:08x}", rand::random::<u32>());
        let lasting: Vec<Entry> = change.totals.iter().chain(&change.recent).copied().collect();
        if !lasting.is_empty() {
            let name = format!("{CHANGE}{suffix}");
            let value = pack(&lasting, self.config.max_size);
            self.set(&name, &value, Some(self.config.lifetime_seconds));
        }
        if !change.session.is_empty() {
            let name = format!("{SESSION_CHANGE}{suffix}");
            self.set(&name, &pack(&change.session, self.config.max_size), None);
        }
    }

    pub fn image(&mut self, name: &str, ad_id: i64, zone_id: i64) {
        self.set(&format!("{IMAGE}{name}"), &format!("{ad_id}_{zone_id}"), None);
    }

    /// `seconds` is empty for cookies that end with the browser session, 0 to remove one.
    fn set(&mut self, name: &str, value: &str, seconds: Option<i64>) {
        if !self.config.enabled {
            return;
        }
        let mut cookie = Cookie::build((name, value)).path("/").http_only(true);
        if self.secure {
            // Tags run on other sites, which browsers only allow for secure cookies.
            cookie = cookie.same_site(SameSite::None).secure(true);
        }
        if !self.config.domain.is_empty() {
            cookie = cookie.domain(self.config.domain.as_str());
        }
        if let Some(seconds) = seconds {
            cookie = cookie.max_age(Duration::seconds(seconds));
        }
        if let Ok(value) = cookie.to_string().parse() {
            self.headers.append(SET_COOKIE, value);
        }
    }
}

/// Drops the oldest entries if the cookie would get too large.
fn pack(entries: &[Entry], max_size: usize) -> String {
    let mut parts = Vec::new();
    let mut size = 0;
    for entry in entries.iter().rev() {
        let part = entry.encode();
        size += part.len() + 1;
        if size > max_size {
            break;
        }
        parts.push(part);
    }
    parts.reverse();
    parts.join(".")
}

/// The size that each cookie may have so that they fit together. Small ones leave their room to the
/// others, and none can push out another.
fn fair_share(mut sizes: Vec<usize>, mut room: usize) -> usize {
    sizes.sort_unstable();
    for (index, size) in sizes.iter().enumerate() {
        let share = room / (sizes.len() - index);
        if *size > share {
            return share;
        }
        room -= size;
    }
    usize::MAX
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const NOW: i64 = 1_800_000_000;

    /// A browser that keeps cookies.
    #[derive(Default)]
    struct Browser(IndexMap<String, String>);

    impl Browser {
        fn read(&self) -> ViewerCookies {
            let header: Vec<String> =
                self.0.iter().map(|(name, value)| format!("{name}={value}")).collect();
            let mut headers = HeaderMap::new();
            headers.insert(COOKIE, header.join("; ").parse().unwrap());
            ViewerCookies::read(&headers, &Cookies::default())
        }

        fn answer(&mut self, write: impl FnOnce(&mut CookieWriter)) {
            let mut headers = HeaderMap::new();
            let config = Cookies::default();
            write(&mut CookieWriter { headers: &mut headers, config: &config, secure: true });
            for header in headers.get_all(SET_COOKIE) {
                let cookie = Cookie::parse(header.to_str().unwrap()).unwrap();
                assert_eq!((cookie.http_only(), cookie.secure()), (Some(true), Some(true)));
                if cookie.max_age() == Some(Duration::ZERO) {
                    self.0.shift_remove(cookie.name());
                } else {
                    self.0.insert(cookie.name().into(), cookie.value().into());
                }
            }
        }
    }

    fn capped(kind: char, id: i64, rule: CapRule, state: &State) -> Change {
        let mut change = Change::default();
        change.cap(kind, rule, id, &state.ads, NOW);
        change
    }

    #[test]
    fn a_viewer_is_known_once_a_cookie_comes_back() {
        let mut browser = Browser::default();
        let first = browser.read();
        assert_eq!(first.viewer, Viewer::New);
        browser.answer(|cookies| cookies.identify(&first, false));
        assert_eq!(browser.read().viewer, Viewer::Known);

        let off = Cookies { enabled: false, ..Cookies::default() };
        assert_eq!(ViewerCookies::read(&HeaderMap::new(), &off).viewer, Viewer::Known);
    }

    #[test]
    fn beacons_sent_in_parallel_are_all_counted() {
        let rule = CapRule { total: 5, session: 5, block: 60 };
        let mut browser = Browser::default();
        let page = browser.read();
        for id in [1, 2, 1] {
            browser.answer(|cookies| cookies.change(&capped('a', id, rule, &page.state)));
        }
        let merged = browser.read();
        assert!(merged.needs_merge());
        assert_eq!(merged.state.ads.total, IndexMap::from([(1, 2), (2, 1)]));
        assert_eq!(merged.state.ads.session, IndexMap::from([(1, 2), (2, 1)]));
        assert_eq!(merged.state.ads.last[&1], NOW);

        browser.answer(|cookies| cookies.state(&merged));
        let packed = browser.read();
        assert!(!packed.needs_merge(), "changes are removed once merged");
        assert_eq!(packed.state, merged.state);
        assert_eq!(browser.0.len(), 3);
    }

    #[test]
    fn a_cap_that_starts_again_counts_every_view() {
        let rule = CapRule { total: 3, session: 3, block: 60 };
        let mut browser = Browser::default();
        for _ in 0..3 {
            let state = browser.read().state;
            browser.answer(|cookies| cookies.change(&capped('a', 1, rule, &state)));
        }
        // The waiting time is over, and the next page shows the ad twice.
        let page = browser.read();
        assert_eq!((page.state.ads.total[&1], page.state.ads.session[&1]), (3, 3));
        browser.answer(|cookies| cookies.state(&page));
        for _ in 0..2 {
            browser.answer(|cookies| cookies.change(&capped('a', 1, rule, &page.state)));
        }
        let merged = browser.read().state;
        assert_eq!((merged.ads.total[&1], merged.ads.session[&1]), (2, 2));
    }

    #[test]
    fn a_new_period_starts_after_the_views_of_the_last_one() {
        let rule = CapRule { total: 2, session: 2, block: 60 };
        let at = |now: i64, state: &State| {
            let mut change = Change::default();
            change.cap('a', rule, 1, &state.ads, now);
            change
        };
        let mut browser = Browser::default();
        let first = browser.read();
        browser.answer(|cookies| cookies.change(&at(NOW, &first.state)));
        let page = browser.read();
        browser.answer(|cookies| cookies.state(&page));
        // The second view fills the period. Its change is not merged when the waiting time is over
        // and the next view starts a new period.
        let page = browser.read();
        browser.answer(|cookies| cookies.change(&at(NOW + 10, &page.state)));
        let page = browser.read();
        assert_eq!((page.state.ads.total[&1], page.state.ads.session[&1]), (2, 2));
        browser.answer(|cookies| cookies.change(&at(NOW + 80, &page.state)));
        let merged = browser.read().state;
        assert_eq!((merged.ads.total[&1], merged.ads.session[&1]), (1, 1));
        assert_eq!(merged.ads.last[&1], NOW + 80);
    }

    #[test]
    fn a_view_that_starts_a_new_period_counts_as_its_first_for_the_next_ad_of_the_page() {
        let mut viewer = Browser::default().read();
        let rule = CapRule { total: 2, session: 2, block: 60 };
        let view = |at: i64, state: &mut State| {
            let mut change = Change::default();
            change.cap('a', rule, 7, &state.ads, at);
            state.apply(&change);
            (state.ads.total[&7], state.ads.session[&7])
        };
        assert_eq!(view(NOW, &mut viewer.state), (1, 1));
        assert_eq!(view(NOW + 1, &mut viewer.state), (2, 2));
        // Once the waiting time is over, the ad may be shown again, and its periods start again.
        assert_eq!(view(NOW + 62, &mut viewer.state), (1, 1));
        assert_eq!(viewer.state.ads.last[&7], NOW + 62);
    }

    #[test]
    fn the_oldest_entries_make_room_whatever_they_are() {
        let mut viewer = Browser::default().read();
        let rule = CapRule { total: 9, session: 9, block: 60 };
        for id in 1..=400 {
            let mut change = Change::default();
            change.cap('z', rule, id, &viewer.state.zones, NOW + id);
            viewer.state.apply(&change);
        }
        let mut latest = Change::default();
        latest.cap('a', rule, 7, &viewer.state.ads, NOW + 1000);
        viewer.state.apply(&latest);
        let mut browser = Browser::default();
        browser.answer(|cookies| cookies.state(&viewer));
        let kept = browser.read().state;
        assert_eq!((kept.ads.total.get(&7), kept.ads.session.get(&7)), (Some(&1), Some(&1)));
        let zones = &kept.zones.total;
        assert_eq!((zones.contains_key(&1), zones.contains_key(&400)), (false, true));
    }

    #[test]
    fn many_views_never_push_out_a_click() {
        let mut viewer = Browser::default().read();
        let mut click = Change::default();
        click.recent.push(Entry { zone_id: Some(2), ..Entry::new('k', 5, NOW) });
        viewer.state.apply(&click);
        let rule = CapRule { total: 9, session: 9, block: 60 };
        for id in 1..=500 {
            let mut view = Change::default();
            for kind in ['a', 'c', 'z'] {
                view.cap(kind, rule, id, &Seen::default(), NOW + id);
            }
            view.recent.push(Entry { zone_id: Some(2), ..Entry::new('v', id, NOW + id) });
            viewer.state.apply(&view);
        }
        let mut browser = Browser::default();
        browser.answer(|cookies| cookies.state(&viewer));
        assert!(browser.0.values().all(|value| value.len() <= Cookies::default().max_size));
        // Proxies refuse requests whose cookies are longer than 8 KB together.
        let sizes = browser.0.iter().map(|(name, value)| name.len() + value.len() + 3);
        let together: usize = sizes.sum();
        assert!(together <= 6 * 1024 + 200, "{together} bytes together");
        let kept = browser.read().state;
        assert_eq!(kept.clicks, IndexMap::from([(5, Action { at: NOW, zone_id: 2 })]));
        for seen in [&kept.ads, &kept.campaigns, &kept.zones] {
            assert_eq!((seen.last.contains_key(&500), seen.total.contains_key(&500)), (true, true));
        }
    }

    #[test]
    fn small_cookies_leave_their_room_to_others() {
        assert_eq!(fair_share(vec![10, 20, 30], 60), usize::MAX);
        assert_eq!(fair_share(vec![100, 10, 100], 110), 50);
        assert_eq!(fair_share(vec![], 10), usize::MAX);
    }

    #[test]
    fn only_cookies_that_change_are_written() {
        let rule = CapRule { total: 9, session: 0, block: 60 };
        let mut viewer = Browser::default().read();
        viewer.state.apply(&capped('a', 1, rule, &viewer.state));
        let mut browser = Browser::default();
        browser.answer(|cookies| cookies.state(&viewer));
        let mut viewer = browser.read();
        viewer.state.apply(&capped('c', 2, rule, &viewer.state));
        let mut headers = HeaderMap::new();
        let config = Cookies::default();
        CookieWriter { headers: &mut headers, config: &config, secure: true }.state(&viewer);
        let mut names: Vec<_> = headers
            .get_all(SET_COOKIE)
            .iter()
            .map(|header| Cookie::parse(header.to_str().unwrap()).unwrap().name().to_owned())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["reoxide_rc", "reoxide_tc"]);
    }

    #[test]
    fn times_are_remembered_as_long_as_counts() {
        let mut viewer = Browser::default().read();
        viewer.state.apply(&capped(
            'a',
            1,
            CapRule { total: 2, session: 0, block: 9 },
            &viewer.state,
        ));
        let mut headers = HeaderMap::new();
        let config = Cookies::default();
        CookieWriter { headers: &mut headers, config: &config, secure: true }.state(&viewer);
        let ages: Vec<_> = headers
            .get_all(SET_COOKIE)
            .iter()
            .map(|header| Cookie::parse(header.to_str().unwrap()).unwrap().max_age())
            .collect();
        assert_eq!(ages, [Some(Duration::seconds(config.lifetime_seconds)); 2]);
    }

    #[test]
    fn the_oldest_entries_make_room() {
        let mut viewer = Browser::default().read();
        for id in 1..=1000 {
            let change = capped('a', id, CapRule { total: 9, ..CapRule::default() }, &viewer.state);
            viewer.state.apply(&change);
        }
        let mut browser = Browser::default();
        browser.answer(|cookies| cookies.state(&viewer));
        assert!(browser.0.values().all(|value| value.len() <= Cookies::default().max_size));
        let total = browser.read().state.ads.total;
        assert_eq!((total.contains_key(&1000), total.contains_key(&1)), (true, false));
    }

    #[test]
    fn broken_cookies_are_ignored() {
        let mut browser = Browser::default();
        for (name, value) in [
            ("reoxide_ta", "a1_2.a.x5_1.a-3_1.a9_x.é1_1"),
            ("reoxide_rv", "v7_100_9.v8_100_x.b3_99999999999999999999"),
            ("reoxide_d1", "A1_1"),
            ("other", "a5_5"),
        ] {
            browser.0.insert(name.into(), value.into());
        }
        // Cookies outside of ASCII do not reach the header parser at all.
        browser.0["reoxide_ta"] = "a1_2.a.x5_1.a-3_1.a9_x".into();
        let state = browser.read().state;
        assert_eq!(state.ads.total, IndexMap::from([(1, 3)]));
        assert_eq!(state.views, IndexMap::from([(7, Action { at: 100, zone_id: 9 })]));
        assert!(state.counted_clicks.is_empty());
    }

    #[test]
    fn entries_of_unknown_kinds_are_ignored() {
        let mut browser = Browser::default();
        for (name, value) in [
            ("reoxide_sa", "x1_1.a2_3"),
            ("reoxide_rx", "x1_5.b4_100"),
            ("reoxide_d1", "X1_0.X2_1.b5_200"),
            ("reoxide_e1", "x1_0.x2_1"),
        ] {
            browser.0.insert(name.into(), value.into());
        }
        let state = browser.read().state;
        let expected = State {
            ads: Seen { session: IndexMap::from([(2, 3)]), ..Seen::default() },
            counted_clicks: IndexMap::from([(4, 100), (5, 200)]),
            ..State::default()
        };
        assert_eq!(state, expected);
    }

    #[test]
    fn viewers_get_an_id_of_their_own_if_the_settings_say_so() {
        let mut browser = Browser::default();
        let first = browser.read();
        browser.answer(|cookies| cookies.identify(&first, true));
        let id = browser.0[ID].clone();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id}");
        // A viewer who has one keeps it.
        let known = browser.read();
        browser.answer(|cookies| cookies.identify(&known, true));
        assert_eq!(browser.0[ID], id);
    }

    /// An ad without caps, whose campaign has a tracker if there is a window for views.
    fn ad(id: i64, view_window: u32) -> Ad {
        Ad {
            id,
            campaign_id: id * 10,
            advertiser_id: 1,
            active: true,
            ends_at: None,
            creative: reoxide_core::model::Creative::Text,
            format: String::new(),
            keywords: String::new(),
            width: 0,
            height: 0,
            click_url: String::new(),
            target: String::new(),
            alt: String::new(),
            body: String::new(),
            prepend: String::new(),
            append: String::new(),
            iframe_friendly: true,
            targeting: Default::default(),
            cap: CapRule::default(),
            campaign_cap: CapRule::default(),
            show_capped_without_cookie: false,
            companion: false,
            one_campaign_per_page: false,
            view_window,
            click_window: 0,
        }
    }

    #[test]
    fn a_click_that_is_counted_once_per_period_is_remembered() {
        let mut browser = Browser::default();
        let click = Change::click(&ad(5, 0), 9, 60, NOW);
        assert_eq!(click.recent, [Entry::new('b', 5, NOW)], "no window for conversions");
        browser.answer(|cookies| cookies.change(&click));
        let merged = browser.read();
        assert_eq!(merged.state.counted_clicks, IndexMap::from([(5, NOW)]));
        browser.answer(|cookies| cookies.state(&merged));
        assert_eq!(browser.0.get("reoxide_rb").map(String::as_str), Some("b5_1800000000"));
    }

    #[test]
    fn views_are_remembered_for_conversions_only_with_a_window() {
        let state = State::default();
        assert_eq!(Change::view(&state, &ad(5, 0), None, NOW), Change::default());
        let view = Change::view(&state, &ad(5, 60), None, NOW);
        assert_eq!(view.recent, [Entry { zone_id: Some(0), ..Entry::new('v', 5, NOW) }]);
        let mut browser = Browser::default();
        browser.answer(|cookies| cookies.change(&view));
        let views = browser.read().state.views;
        assert_eq!(views, IndexMap::from([(5, Action { at: NOW, zone_id: 0 })]));
    }

    fn written(
        config: &Cookies,
        secure: bool,
        write: impl FnOnce(&mut CookieWriter),
    ) -> Vec<String> {
        let mut headers = HeaderMap::new();
        write(&mut CookieWriter { headers: &mut headers, config, secure });
        let values = headers.get_all(SET_COOKIE).iter();
        values.map(|value| value.to_str().unwrap().to_owned()).collect()
    }

    #[test]
    fn nothing_is_written_if_cookies_are_turned_off() {
        let off = Cookies { enabled: false, ..Cookies::default() };
        let viewer = Browser::default().read();
        let mut change = Change::default();
        change.recent.push(Entry::new('b', 5, NOW));
        let found = written(&off, true, |cookies| {
            cookies.identify(&viewer, false);
            cookies.change(&change);
            cookies.image("a1", 5, 9);
        });
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn cookies_can_be_shared_with_other_hosts_of_a_domain() {
        let shared = Cookies { domain: "ads.example".into(), ..Cookies::default() };
        let found = written(&shared, false, |cookies| cookies.image("a1", 5, 9));
        assert_eq!(found, ["reoxide_n_a1=5_9; HttpOnly; Path=/; Domain=ads.example"]);
    }

    #[test]
    fn a_cookie_that_cannot_be_a_header_is_left_out() {
        let broken = Cookies { domain: "exämple.se".into(), ..Cookies::default() };
        let found = written(&broken, true, |cookies| cookies.image("a1", 5, 9));
        assert_eq!(found, Vec::<String>::new());
    }

    proptest! {
        #[test]
        fn reading_never_fails(value in "[ -~]{0,200}") {
            let mut headers = HeaderMap::new();
            let header = format!("reoxide_ta={value}; reoxide_rk={value}; reoxide_d1={value}; reoxide_e1={value}");
            headers.insert(COOKIE, header.parse().unwrap());
            let _ = ViewerCookies::read(&headers, &Cookies::default());
        }
    }
}
