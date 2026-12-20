//! Counts views, clicks and conversions.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::rejection::RawFormRejection;
use axum::extract::{RawForm, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, LOCATION};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use reoxide_core::model::{Ad, Zone, ZoneKind};
use reoxide_core::render::Placement;
use reoxide_core::signing::{Claim, Purpose, is_safe_destination};
use reoxide_entity::enums::{ConversionAction, VariableMethod, VariableType};
use url::form_urlencoded;
use uuid::Uuid;

use super::serve::{Addresses, cookie_writer, placement};
use super::tags::{js_string, minify};
use super::viewer::{Action, Change};
use super::visitor::Visitor;
use crate::app::App;
use crate::catalog::{Tracker, Variable};
use crate::counter::{Conversion, Details, Event, Key, Tracked, Values};

/// Parameters of a click URL. All others are passed on to the destination.
const CLICK_PARAMS: &[&str] =
    &["b", "z", "t", "s", "u", "n", "cb", "log", "source", "trackonly", "zoneid", "bannerid"];
const MAX_VALUE: usize = 1000;

/// A transparent image of one pixel.
pub fn pixel(mut headers: HeaderMap) -> Response {
    const GIF: &str = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
    let gif = base64::engine::general_purpose::STANDARD.decode(GIF).expect("valid base64");
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("image/gif"));
    (headers, gif).into_response()
}

fn no_store() -> HeaderMap {
    HeaderMap::from_iter([(CACHE_CONTROL, HeaderValue::from_static("private, no-store"))])
}

/// Whether the URL was made by us for this purpose and has not expired.
fn is_signed(app: &App, visitor: &Visitor, purpose: Purpose, validity: u32) -> bool {
    let claim = Claim {
        purpose,
        ad_id: visitor.id("b").unwrap_or(0),
        zone_id: visitor.id("z").unwrap_or(0),
        issued_at: visitor.id("t").unwrap_or(0),
    };
    app.signer.verify(&claim, visitor.param("s"), validity, visitor.now.timestamp())
}

/// Beacon of an ad that was shown, or of a zone that had none.
pub async fn view(State(app): State<Arc<App>>, method: Method, visitor: Visitor) -> Response {
    let settings = &visitor.snapshot.settings;
    let mut headers = no_store();
    let validity = settings.delivery.view_url_validity;
    if method != Method::GET || !is_signed(&app, &visitor, Purpose::Impression, validity) {
        return pixel(headers);
    }
    let (ad_id, zone_id) = (visitor.id("b").unwrap_or(0), visitor.id("z").unwrap_or(0));
    let ad = visitor.snapshot.catalog.ads.get(&ad_id);
    let is_running = ad_id == 0 || ad.is_some_and(|ad| ad.active);
    let is_blocked = settings.logging.block_inactive && !is_running;
    if settings.logging.impressions && visitor.counts && !is_blocked {
        let interval_start = visitor.interval_start();
        app.counter.count([Key { interval_start, event: Event::Impression, ad_id, zone_id }]).await;
    }
    let mut cookies = cookie_writer(&app, &visitor, &mut headers);
    cookies.identify(&visitor.cookies, settings.logging.identify_viewers);
    if let Some(ad) = ad {
        let zone = visitor.snapshot.catalog.zones.get(&zone_id);
        let now = visitor.now.timestamp();
        cookies.change(&Change::view(&visitor.cookies.state, ad, zone.map(AsRef::as_ref), now));
    }
    pixel(headers)
}

/// Something a video player did with an ad.
pub async fn event(State(app): State<Arc<App>>, method: Method, visitor: Visitor) -> Response {
    let settings = &visitor.snapshot.settings;
    let name = reoxide_core::vast::event_names().find(|name| *name == visitor.param("e"));
    if let Some(name) = name.filter(|_| method == Method::GET && visitor.counts)
        && is_signed(
            &app,
            &visitor,
            Purpose::Video { event: name },
            settings.delivery.view_url_validity,
        )
    {
        let (ad_id, zone_id) = (visitor.id("b").unwrap_or(0), visitor.id("z").unwrap_or(0));
        let interval_start = visitor.interval_start();
        app.counter
            .count([Key { interval_start, event: Event::Video(name), ad_id, zone_id }])
            .await;
    }
    pixel(no_store())
}

/// The ad of a zone that has no other, as in Revive's `_getZoneAd`. With several, nothing says
/// which of them was shown, and somebody would pay for a click on another one.
fn only_ad(zone: &Zone) -> Option<Arc<Ad>> {
    let mut candidates = zone.pool.iter();
    let only = candidates.next()?;
    candidates.next().is_none().then(|| only.ad.clone())
}

/// Anybody can write any zone into an address or a cookie. One that does not exist is none.
fn known_zone(visitor: &Visitor, zone_id: i64) -> i64 {
    if visitor.snapshot.catalog.zones.contains_key(&zone_id) { zone_id } else { 0 }
}

/// Banners can also be forms that are sent to the click URL.
pub async fn click(
    State(app): State<Arc<App>>,
    method: Method,
    visitor: Visitor,
    form: Result<RawForm, RawFormRejection>,
) -> Response {
    let fields = match form {
        Ok(RawForm(fields)) if method == Method::POST => fields,
        Err(problem @ RawFormRejection::BytesRejection(_)) => return problem.into_response(),
        _ => Default::default(),
    };
    let settings = &visitor.snapshot.settings;
    let catalog = &visitor.snapshot.catalog;
    let mut headers = no_store();
    let given = visitor.params.get("u").map(String::as_str).filter(|url| !url.is_empty());
    let validity = settings.delivery.click_url_validity;
    // Our own address for the ad needs no signature, unless it is meant to expire. Any other one
    // does, or the server would redirect anybody anywhere.
    let mut is_static = false;
    if given.is_some() || validity > 0 {
        // Images in emails and on pages are static, so their clicks cannot carry a signature.
        let is_image = given.is_none() && !visitor.param("n").is_empty();
        let zone = visitor.id("zoneid").and_then(|id| catalog.zones.get(&id));
        let is_email = given.is_none() && zone.is_some_and(|zone| zone.kind == ZoneKind::Email);
        let purpose = Purpose::Click { destination: given };
        is_static = !is_signed(&app, &visitor, purpose, validity);
        if is_static && !is_image && !is_email {
            return (StatusCode::FORBIDDEN, headers).into_response();
        }
    }
    // What only an address with a signature contains does not count without it.
    let id = |signed: &str, name: &str| {
        visitor.id(signed).filter(|_| !is_static).or_else(|| visitor.id(name))
    };

    let (ad, zone_id) = if let Some((ad_id, zone_id)) = visitor.cookies.image(visitor.param("n")) {
        (catalog.ads.get(&ad_id).cloned(), zone_id)
    } else {
        let zone_id = id("z", "zoneid").unwrap_or(0);
        match id("b", "bannerid").filter(|id| *id > 0) {
            Some(ad_id) => (catalog.ads.get(&ad_id).cloned(), zone_id),
            None => (catalog.zones.get(&zone_id).and_then(|zone| only_ad(zone)), zone_id),
        }
    };
    let Some(ad) = ad.filter(|ad| ad.active || !settings.logging.block_inactive) else {
        return (StatusCode::NOT_FOUND, headers).into_response();
    };
    let zone_id = known_zone(&visitor, zone_id);

    let wants_count = settings.logging.clicks && visitor.param("log") != "no";
    let is_click = matches!(method, Method::GET | Method::POST);
    if wants_count && is_click && !is_repeated(&visitor, &ad) {
        if visitor.counts {
            let interval_start = visitor.interval_start();
            let key = Key { interval_start, event: Event::Click, ad_id: ad.id, zone_id };
            app.counter.count([key]).await;
        }
        let block = settings.logging.click_block_seconds;
        let change = Change::click(&ad, zone_id, block, visitor.now.timestamp());
        cookie_writer(&app, &visitor, &mut headers).change(&change);
    }
    let identify = settings.logging.identify_viewers;
    cookie_writer(&app, &visitor, &mut headers).identify(&visitor.cookies, identify);

    if visitor.flag("trackonly") {
        return (StatusCode::NO_CONTENT, headers).into_response();
    }
    let website_id = catalog.zones.get(&zone_id).map_or(0, |zone| zone.website_id);
    let destination = match given {
        Some(url) => Some(url.to_owned()),
        None => {
            let placement = Placement { zone_id, website_id, ..placement(&visitor, "") };
            own_destination(&app, &ad, &placement)
        }
    };
    match destination.and_then(|url| redirect_target(&url, &visitor, &fields)) {
        Some(address) => {
            headers.insert(LOCATION, address);
            (StatusCode::FOUND, headers).into_response()
        }
        None => (StatusCode::NOT_FOUND, headers).into_response(),
    }
}

fn is_repeated(visitor: &Visitor, ad: &Ad) -> bool {
    let block = i64::from(visitor.snapshot.settings.logging.click_block_seconds);
    let last = visitor.cookies.state.counted_clicks.get(&ad.id).copied();
    is_blocked(last, block, visitor.now.timestamp())
}

/// Whether a click at `now` is within `block` seconds of the last one that was counted, the last
/// second included, as in Revive's `MAX_Delivery_log_isClickBlocked`.
fn is_blocked(last: Option<i64>, block: i64, now: i64) -> bool {
    block > 0 && last.is_some_and(|last| now <= last + block)
}

/// Where the ad itself leads. Nobody signed what this request says, so it may fill in the rest of
/// the address, but not decide whose it is.
fn own_destination(app: &App, ad: &Ad, placement: &Placement) -> Option<String> {
    let addresses = Addresses::of(app);
    let renderer = addresses.renderer(app);
    let nothing = HashMap::new();
    let blank =
        Placement { source: "", page_url: "", referrer: "", params: &nothing, ..*placement };
    let (url, fixed) = (renderer.destination(ad, placement), renderer.destination(ad, &blank));
    let owner = |address: &str| {
        let url = url::Url::parse(address).ok().filter(|url| !url.cannot_be_a_base())?;
        Some(url[..url::Position::BeforePath].to_owned())
    };
    (url == fixed || owner(&url).is_some_and(|it| Some(it) == owner(&fixed))).then_some(url)
}

/// Adds the parameters and form fields that are not ours, so that pages can pass something on to
/// the shop. What its address already says stays, as in Revive's `MAX_querystringGetDestinationUrl`.
fn redirect_target(destination: &str, visitor: &Visitor, fields: &[u8]) -> Option<HeaderValue> {
    if !is_safe_destination(destination) {
        return None;
    }
    let mut url = url::Url::parse(destination).ok()?;
    let taken: HashSet<String> = url.query_pairs().map(|(name, _)| name.into_owned()).collect();
    let is_extra = |name: &str| !CLICK_PARAMS.contains(&name) && !taken.contains(name);
    let mut extra: Vec<(Cow<str>, Cow<str>)> = visitor
        .params
        .iter()
        .filter(|(name, _)| is_extra(name))
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    extra.sort();
    extra.extend(form_urlencoded::parse(fields).filter(|(name, _)| is_extra(name)));
    // Phone numbers and mail addresses take nothing else.
    if !extra.is_empty() && !url.cannot_be_a_base() {
        url.query_pairs_mut().extend_pairs(extra);
    }
    location(url.as_str())
}

/// An address for the `Location` header, where other letters than ASCII are percent-encoded.
pub fn location(address: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(url::Url::parse(address).ok()?.as_str()).ok()
}

/// The latest view or click that led to this conversion, if there is one in time.
fn cause(visitor: &Visitor, tracker_id: i64, tracker: &Tracker) -> Option<Conversion> {
    let now = visitor.now.timestamp();
    let state = &visitor.cookies.state;
    let views = state.views.iter().map(|entry| (ConversionAction::View, entry));
    let clicks = state.clicks.iter().map(|entry| (ConversionAction::Click, entry));
    let (_, conversion) = views
        .chain(clicks)
        .filter_map(|(action, (ad_id, Action { at, zone_id }))| {
            let ad = visitor.snapshot.catalog.ads.get(ad_id)?;
            let status = *tracker.campaigns.get(&ad.campaign_id)?;
            let window = match action {
                ConversionAction::View => ad.view_window,
                ConversionAction::Click => ad.click_window,
            };
            let ago = now - at;
            // Unlike in Revive, the same second counts: landing pages can be that fast, and the
            // conversion would be lost or go to an older view.
            if window == 0 || ago < 0 || ago > i64::from(window) {
                return None;
            }
            let conversion = Conversion {
                key: Uuid::new_v4(),
                tracker_id,
                ad_id: *ad_id,
                zone_id: known_zone(visitor, *zone_id),
                at: visitor.now,
                action,
                action_at: DateTime::from_timestamp(*at, 0)?,
                window_seconds: i32::try_from(window).unwrap_or(i32::MAX),
                status,
                ip: visitor.ip.to_string(),
                visitor: Default::default(),
            };
            // A click beats a view at the same time.
            Some(((ago, action == ConversionAction::View), conversion))
        })
        .min_by_key(|(order, _)| *order)?;
    Some(conversion)
}

fn find_conversion(app: &App, visitor: &Visitor, method: &Method) -> Option<Conversion> {
    let is_wanted = visitor.snapshot.settings.logging.conversions && visitor.counts;
    let tracker_id = visitor.id("trackerid").filter(|_| is_wanted && method == Method::GET)?;
    let mut conversion = cause(visitor, tracker_id, visitor.snapshot.trackers.get(&tracker_id)?)?;
    let facts = visitor.facts(app);
    let versioned = |name: String, version: &str| {
        if name.is_empty() { name } else { format!("{name} {version}").trim().to_owned() }
    };
    let language = facts.language.split([',', ';']).next().unwrap_or_default().trim();
    let short = |value: &str| value.chars().filter(|c| !c.is_control()).take(MAX_VALUE).collect();
    conversion.visitor = Details {
        country: facts.geo.country,
        language: short(language),
        host: facts.host,
        browser: short(&versioned(facts.browser, &facts.browser_version)),
        os: short(&versioned(facts.os, &facts.os_version)),
    };
    Some(conversion)
}

/// Values of a tracker's variables in the request, cleaned up for their type.
fn values(visitor: &Visitor, variables: &[Variable]) -> Vec<(i64, String)> {
    variables
        .iter()
        .filter_map(|variable| {
            let value = visitor.param(&variable.name);
            if value.is_empty() || value == "undefined" {
                return None;
            }
            Some((variable.id, clean(value, variable.data_type)?))
        })
        .collect()
}

fn clean(value: &str, data_type: VariableType) -> Option<String> {
    match data_type {
        VariableType::Numeric => {
            // Without currencies and the like, and up to a second point: "299.50 kr." is 299.50.
            // What has no digits is 0. Same as a cast to a float in PHP.
            let digits: String =
                value.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
            let end = digits.match_indices('.').nth(1).map_or(digits.len(), |(at, _)| at);
            let number = digits[..end].trim_end_matches('.');
            let number = if number.is_empty() { "0" } else { number };
            Some(number.parse::<rust_decimal::Decimal>().ok()?.to_string())
        }
        VariableType::String => {
            // Postgres refuses some control characters, and none belongs into an order number.
            Some(value.chars().filter(|c| !c.is_control()).take(MAX_VALUE).collect())
        }
        VariableType::Date => Some(date(value.trim())?.format("%Y-%m-%d %H:%M:%S").to_string()),
    }
}

fn without_last_word<'a>(value: &&'a str) -> Option<&'a str> {
    Some(value.rsplit_once(char::is_whitespace)?.0.trim_end())
}

/// Dates as shops write them, with the meaning PHP's `strtotime` gives them: between slashes the
/// month comes first, between dots and dashes the day. The time stays the one of the shop.
fn date(value: &str) -> Option<NaiveDateTime> {
    const DATES: [&str; 13] = [
        "%Y-%m-%d",
        "%Y/%m/%d",
        "%Y.%m.%d",
        "%Y%m%d",
        "%m/%d/%Y",
        "%m/%d/%y",
        "%d-%m-%Y",
        "%d.%m.%Y",
        "%d %B %Y",
        "%B %d, %Y",
        "%B %d %Y",
        "%a, %d %B %Y",
        "%a %B %d %Y",
    ];
    /// Enough for the name of a timezone, as in `GMT+0100 (Central European Summer Time)`.
    const WORDS_AFTER: usize = 8;
    const TIMES: [&str; 6] =
        ["T%H:%M:%S%.f", " %H:%M:%S%.f", "T%H:%M", " %H:%M", " %I:%M:%S %p", " %I:%M %p"];
    let with_offset = DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_rfc2822(value))
        .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f%z"));
    if let Ok(time) = with_offset {
        return Some(time.naive_local());
    }
    let parse = |value: &str| {
        DATES.iter().find_map(|date| {
            // `%Y` also takes two digits, and would read 12/01/26 as a day in the year 12.
            let is_recent = |time: &NaiveDateTime| time.year() >= 1000;
            let day = NaiveDate::parse_from_str(value, date).ok();
            day.map(|day| day.and_time(NaiveTime::MIN)).filter(is_recent).or_else(|| {
                let formats = TIMES.iter().map(|time| format!("{date}{time}"));
                formats
                    .into_iter()
                    .find_map(|format| NaiveDateTime::parse_from_str(value, &format).ok())
                    .filter(is_recent)
            })
        })
    };
    // Something may follow that nobody needs, such as the name of a timezone.
    std::iter::successors(Some(value), without_last_word)
        .take(1 + WORDS_AFTER)
        .find_map(parse)
        .or_else(|| parse(value.get(..19)?))
        .or_else(|| parse(value.get(..10)?))
}

/// Image on a page that only buyers see.
pub async fn conversion(State(app): State<Arc<App>>, method: Method, visitor: Visitor) -> Response {
    if let Some(conversion) = find_conversion(&app, &visitor, &method) {
        let tracker = &visitor.snapshot.trackers[&conversion.tracker_id];
        let values =
            Values { conversion: conversion.key, values: values(&visitor, &tracker.variables) };
        app.counter.track([Tracked::Conversion(conversion), Tracked::Values(values)]).await;
    }
    pixel(no_store())
}

/// Same as a script, which can also read values from the page.
pub async fn conversion_script(
    State(app): State<Arc<App>>,
    method: Method,
    visitor: Visitor,
) -> Response {
    let mut headers = no_store();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/javascript; charset=utf-8"));
    let tracker = visitor.id("trackerid").and_then(|id| visitor.snapshot.trackers.get(&id));
    let Some(tracker) = tracker else { return (headers, String::new()).into_response() };
    let found = find_conversion(&app, &visitor, &method);
    let reported = found.as_ref().map(|conversion| (conversion.tracker_id, conversion.key));
    if let Some(conversion) = found {
        app.counter.track([Tracked::Conversion(conversion)]).await;
    } else if !visitor.flag("append") {
        return (headers, String::new()).into_response();
    }
    (headers, collect_script(&app, tracker, reported)).into_response()
}

fn collect_script(app: &App, tracker: &Tracker, reported: Option<(i64, Uuid)>) -> String {
    let readers: String = tracker
        .variables
        .iter()
        .map(|variable| {
            let name = js_string(&variable.name);
            match tracker.method {
                VariableMethod::Default | VariableMethod::Js => format!("[{name}],"),
                VariableMethod::Dom => format!("[{name},1],"),
                // Written by the owner of the tracker for exactly this purpose.
                VariableMethod::Custom => format!("[{name},0,function(){{{}\n}}],", variable.code),
            }
        })
        .collect();
    let report = reported.map(|(tracker_id, key)| {
        format!("{}/d/values?trackerid={tracker_id}&conversion={key}", app.options.delivery_url)
    });
    let code = tracker.append_codes.join("\n");
    let script = minify(include_str!("../../assets/conversion.js"));
    format!(
        "{}({},[{readers}],{});",
        script.trim_end().trim_end_matches(';'),
        report.map_or("null".into(), |url| js_string(&url)),
        js_string(&code),
    )
}

/// Values a conversion script has read from the page.
pub async fn conversion_values(
    State(app): State<Arc<App>>,
    method: Method,
    visitor: Visitor,
) -> Response {
    let tracker = visitor.id("trackerid").and_then(|id| visitor.snapshot.trackers.get(&id));
    let conversion = visitor.param("conversion").parse::<Uuid>();
    if let (Some(tracker), Ok(conversion), true) = (tracker, conversion, method == Method::GET) {
        let values = Values { conversion, values: values(&visitor, &tracker.variables) };
        if !values.values.is_empty() {
            app.counter.track([Tracked::Values(values)]).await;
        }
    }
    pixel(no_store())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_is_blocked_until_the_whole_period_has_passed() {
        let at = |after: i64| is_blocked(Some(1000), 60, 1000 + after);
        assert_eq!([at(59), at(60), at(61)], [true, true, false]);
        assert!(!is_blocked(Some(1000), 0, 1000), "without a period nothing is blocked");
        assert!(!is_blocked(None, 60, 1000), "nothing was counted yet");
    }

    #[test]
    fn values_are_cleaned_by_type() {
        let clean = |value: &str, data_type| clean(value, data_type);
        assert_eq!(clean("SEK 1 299.50", VariableType::Numeric).as_deref(), Some("1299.50"));
        assert_eq!(clean("2026-12-19", VariableType::Date).as_deref(), Some("2026-12-19 00:00:00"));
        assert_eq!(
            clean("2026-12-19T08:30:00Z", VariableType::Date).as_deref(),
            Some("2026-12-19 08:30:00")
        );
        assert_eq!(clean("soon", VariableType::Date), None);
        assert_eq!(clean(&"é".repeat(2000), VariableType::String).unwrap().chars().count(), 1000);
        assert_eq!(clean("A\0-\u{7}17", VariableType::String).as_deref(), Some("A-17"));
    }

    #[test]
    fn numbers_are_read_whatever_is_around_them() {
        for (value, number) in [
            ("299.50", "299.50"),
            ("299.50 kr.", "299.50"),
            ("EUR 12.50", "12.50"),
            ("1,299.50", "1299.50"),
            ("1.2.3", "1.2"),
            ("7.", "7"),
            (".5", "0.5"),
            ("free", "0"),
            (".", "0"),
        ] {
            assert_eq!(clean(value, VariableType::Numeric).as_deref(), Some(number), "{value}");
        }
        let endless = "9".repeat(40);
        assert_eq!(clean(&endless, VariableType::Numeric), None, "cannot be stored");
    }

    #[test]
    fn dates_are_read_in_the_ways_shops_write_them() {
        for (value, date) in [
            ("2026-12-01", "2026-12-01 00:00:00"),
            ("2026-12-01 10:11:12", "2026-12-01 10:11:12"),
            ("2026-12-01 10:11:12 CET", "2026-12-01 10:11:12"),
            ("2026-12-01T10:11:12Z", "2026-12-01 10:11:12"),
            ("2026-12-01T10:11:12.345+01:00", "2026-12-01 10:11:12"),
            ("2026-12-01T10:11:12+0100", "2026-12-01 10:11:12"),
            ("2026-12-01 10:11", "2026-12-01 10:11:00"),
            ("2026/12/01", "2026-12-01 00:00:00"),
            ("20261201", "2026-12-01 00:00:00"),
            ("12/01/2026", "2026-12-01 00:00:00"),
            ("01.12.2026", "2026-12-01 00:00:00"),
            ("01-12-2026 10:11", "2026-12-01 10:11:00"),
            ("1 December 2026", "2026-12-01 00:00:00"),
            ("Dec 1, 2026 3:04 PM", "2026-12-01 15:04:00"),
            ("Tue, 01 Dec 2026 10:11:12 +0100", "2026-12-01 10:11:12"),
            ("12/01/26", "2026-12-01 00:00:00"),
            ("11 Dec 2026 UTC", "2026-12-11 00:00:00"),
            ("Dec 1, 2026 CET", "2026-12-01 00:00:00"),
            ("Dec 1, 2026 3:04 PM CET", "2026-12-01 15:04:00"),
            (
                "Tue Dec 01 2026 10:11:12 GMT+0100 (Central European Summer Time)",
                "2026-12-01 10:11:12",
            ),
        ] {
            assert_eq!(clean(value, VariableType::Date).as_deref(), Some(date), "{value}");
        }
        for value in ["soon", "2026-13-01", "é026-12-01", "0", "01.12.26", "11 Dec 202"] {
            assert_eq!(clean(value, VariableType::Date), None, "{value}");
        }
    }
}
