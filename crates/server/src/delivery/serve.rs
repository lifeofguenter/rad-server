//! Picks an ad for a tag and turns it into HTML.

use std::cell::OnceCell;
use std::ops::Deref;
use std::sync::Arc;

use axum::http::HeaderMap;
use reoxide_core::deliver::{Fallback, Visit, Wanted, choose};
use reoxide_core::model::{Ad, Creative, Zone};
use reoxide_core::page::{Block, Page};
use reoxide_core::render::{Endpoints, Placement, Rendered, Renderer};
use reoxide_core::request::{self, Part};
use reoxide_core::signing::is_web_address;
use reoxide_core::targeting::Facts;

use super::viewer::{Change, CookieWriter};
use super::visitor::Visitor;
use crate::app::App;
use crate::counter::{Event, Key};

/// An ad, or whatever is shown instead.
#[derive(Debug, Default)]
pub struct Served {
    pub html: String,
    pub ad: Option<Arc<Ad>>,
    pub zone: Option<Arc<Zone>>,
    pub click_url: String,
    pub log_url: String,
    /// Image to show if there is no ad.
    pub fallback_image: Option<String>,
    /// Zone to count if there is no ad.
    pub blank_zone: Option<i64>,
}

impl Served {
    /// Width and height of the ad, or of its zone if the ad has none. Without either, 0.
    pub fn size(&self) -> (i32, i32) {
        let Some(ad) = &self.ad else { return (0, 0) };
        let zone = self.zone.as_deref();
        let known = |own: i32, of_zone: Option<i32>| {
            if own > 0 { own } else { of_zone.unwrap_or(0).max(0) }
        };
        (
            known(ad.width, zone.and_then(|zone| zone.width)),
            known(ad.height, zone.and_then(|zone| zone.height)),
        )
    }
}

/// Serves the tags of one page, one after the other.
pub struct Server<'a> {
    pub app: &'a App,
    pub visitor: &'a mut Visitor,
    pub page: Page,
    pub block: Block,
    pub wanted: Wanted,
    /// Whether the ad is shown in a page of the ad server, a frame or a window, rather than in the
    /// page that asked. Then that decides whether it has to load securely, as in Revive's
    /// `_adSelectCheckCriteria`, which goes by the request to the ad server.
    pub own_page: bool,
    events: Vec<Key>,
    /// The same for every tag of the page, so they are collected once, and only if a rule asks.
    facts: OnceCell<Facts>,
}

struct LazyFacts<'a> {
    facts: &'a OnceCell<Facts>,
    visitor: &'a Visitor,
    app: &'a App,
}

impl Deref for LazyFacts<'_> {
    type Target = Facts;

    fn deref(&self) -> &Facts {
        self.facts.get_or_init(|| self.visitor.facts(self.app))
    }
}

/// Base addresses, owned so that they can be borrowed by a renderer.
pub struct Addresses {
    delivery: String,
    files: String,
}

impl Addresses {
    pub fn of(app: &App) -> Self {
        let options = &app.options;
        Self { delivery: format!("{}/d", options.delivery_url), files: options.files_url.clone() }
    }

    pub fn renderer<'a>(&'a self, app: &'a App) -> Renderer<'a> {
        let endpoints = Endpoints { delivery: &self.delivery, files: &self.files };
        Renderer { endpoints, signer: &app.signer }
    }
}

impl<'a> Server<'a> {
    pub fn new(app: &'a App, visitor: &'a mut Visitor) -> Self {
        let page = Page::decode(visitor.param("context"));
        let block = Block { ad: visitor.flag("block"), campaign: visitor.flag("blockcampaign") };
        let (wanted, events, facts) = (Wanted::Page, Vec::new(), OnceCell::new());
        Self { app, visitor, page, block, wanted, own_page: false, events, facts }
    }

    pub fn serve(&mut self, parts: &[Part]) -> Served {
        let visitor = &*self.visitor;
        let snapshot = visitor.snapshot.clone();
        let facts = LazyFacts { facts: &self.facts, visitor, app: self.app };
        let state = &visitor.cookies.state;
        let is_direct = !parts.iter().any(|part| matches!(part, Part::Zone(_)));
        let visit = Visit {
            now: visitor.now,
            viewer: visitor.cookies.viewer,
            seen_ads: &state.ads,
            seen_campaigns: &state.campaigns,
            seen_zones: &state.zones,
            facts: &facts,
            secure: self.app.options.is_secure()
                && (self.own_page || !visitor.page_url.starts_with("http:")),
            wanted: self.wanted,
            campaign_id: if is_direct { visitor.id("campaignid") } else { None },
        };
        let choice =
            choose(&snapshot.catalog, &snapshot.config, parts, &visit, &self.page, &mut || {
                rand::random::<f64>()
            });

        let logging = &snapshot.settings.logging;
        let served = match choice.ad {
            Some(chosen) => {
                let zone = chosen.zone;
                let ad = chosen.ad;
                let rendered = self.render(&ad, zone.as_deref(), &choice.prepend, &choice.append);
                let companions = zone.as_ref().map(|zone| zone.companions()).unwrap_or_default();
                self.page.shown(&ad, &companions, self.block);
                Served {
                    html: rendered.html,
                    click_url: rendered.click_url,
                    log_url: rendered.log_url,
                    ad: Some(ad),
                    zone,
                    ..Served::default()
                }
            }
            None => {
                let fallback = &snapshot.settings.fallback;
                let mut image = None;
                let html = match &choice.fallback {
                    Some(Fallback::UnknownZone) => fallback.unknown_zone_html.clone(),
                    Some(Fallback::PausedAccount) => fallback.paused_account_html.clone(),
                    Some(Fallback::InactiveAccount) => fallback.inactive_account_html.clone(),
                    Some(Fallback::Image(found)) => {
                        image = Some(found.image_url.clone());
                        fallback_html(&found.image_url, &found.click_url, visitor)
                    }
                    None if !fallback.image_url.is_empty() => {
                        image = Some(fallback.image_url.clone());
                        fallback_html(&fallback.image_url, "", visitor)
                    }
                    None => String::new(),
                };
                let with_beacon = logging.impressions && self.wanted == Wanted::Page;
                let beacon = match choice.blank_zone.filter(|_| with_beacon) {
                    Some(zone_id) => {
                        let random = random();
                        let placement = Placement { zone_id, ..placement(visitor, &random) };
                        Addresses::of(self.app).renderer(self.app).blank_beacon(&placement)
                    }
                    None => String::new(),
                };
                Served {
                    html: format!("{}{html}{beacon}{}", choice.prepend, choice.append),
                    fallback_image: image,
                    blank_zone: choice.blank_zone,
                    ..Served::default()
                }
            }
        };
        self.note(&served, parts);
        served
    }

    /// Turns an ad into HTML. `prepend` and `append` already include what the zone adds.
    pub fn render(&self, ad: &Ad, zone: Option<&Zone>, prepend: &str, append: &str) -> Rendered {
        let random = random();
        let counts_impressions = self.visitor.snapshot.settings.logging.impressions;
        let placement = Placement {
            zone_id: zone.map_or(0, |zone| zone.id),
            website_id: zone.map_or(0, |zone| zone.website_id),
            with_beacon: counts_impressions && self.wanted == Wanted::Page,
            ..placement(self.visitor, &random)
        };
        Addresses::of(self.app).renderer(self.app).render(ad, &placement, prepend, append)
    }

    /// Counts the request, and the view as well if no beacon is going to.
    fn note(&mut self, served: &Served, parts: &[Part]) {
        let logging = &self.visitor.snapshot.settings.logging;
        let first_zone = parts.iter().find_map(|part| match part {
            Part::Zone(id) => Some(*id),
            Part::Direct(_) => None,
        });
        let known = |id: &i64| self.visitor.snapshot.catalog.zones.contains_key(id);
        let zone_id = match &served.zone {
            Some(zone) => Some(zone.id),
            None if served.ad.is_some() => Some(0),
            None => first_zone.filter(known),
        };
        let ad_id = served.ad.as_ref().map_or(0, |ad| ad.id);
        let interval_start = self.visitor.interval_start();
        let key = |event, zone_id| Key { interval_start, event, ad_id, zone_id };
        if let Some(zone_id) = zone_id.filter(|_| logging.requests && self.visitor.counts) {
            self.events.push(key(Event::Request, zone_id));
        }
        // Nothing follows an image, nor an empty answer to a video player.
        let is_final = match self.wanted {
            Wanted::Page => false,
            Wanted::Image => true,
            Wanted::Video => served.ad.is_none(),
        };
        if is_final && logging.impressions && self.visitor.counts {
            let zone_id = if served.ad.is_some() { zone_id } else { served.blank_zone };
            self.events.extend(zone_id.map(|zone_id| key(Event::Impression, zone_id)));
        }
        if let Some(ad) = &served.ad
            && (is_final || !logging.impressions)
        {
            let now = self.visitor.now.timestamp();
            let state = &mut self.visitor.cookies.state;
            let change = Change::view(state, ad, served.zone.as_deref(), now);
            if change != Change::default() {
                state.apply(&change);
                self.visitor.cookies.changed = true;
            }
        }
    }

    /// Stores the events and writes the viewer's cookies.
    pub async fn finish(self, headers: &mut HeaderMap) {
        self.app.counter.count(self.events).await;
        let mut cookies = cookie_writer(self.app, self.visitor, headers);
        cookies.identify(
            &self.visitor.cookies,
            self.visitor.snapshot.settings.logging.identify_viewers,
        );
        if self.visitor.cookies.changed || self.visitor.cookies.needs_merge() {
            cookies.state(&self.visitor.cookies);
        }
    }
}

/// Keeps caches from answering, and marks the parts of one ad in a page.
pub fn random() -> String {
    format!("{:010x}", rand::random::<u64>() >> 24)
}

pub fn cookie_writer<'a>(
    app: &App,
    visitor: &'a Visitor,
    headers: &'a mut HeaderMap,
) -> CookieWriter<'a> {
    let config = &visitor.snapshot.settings.cookies;
    CookieWriter { headers, config, secure: app.options.is_secure() }
}

/// What a request says about itself. The zone is filled in by the caller.
pub fn placement<'a>(visitor: &'a Visitor, random: &'a str) -> Placement<'a> {
    let target = visitor.param("target");
    let is_name = !target.is_empty()
        && target.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    let outer = visitor.param("ct0");
    Placement {
        zone_id: 0,
        website_id: 0,
        source: &visitor.source,
        page_url: &visitor.page_url,
        referrer: &visitor.referrer,
        target: if is_name { target } else { "" },
        outer_click_url: if is_web_address(outer) { outer } else { "" },
        params: &visitor.params,
        with_text: visitor.flag("withtext"),
        with_beacon: false,
        log_clicks: true,
        now: visitor.now.timestamp(),
        random,
        rel: &visitor.snapshot.settings.delivery.link_rel,
    }
}

fn fallback_html(image_url: &str, click_url: &str, visitor: &Visitor) -> String {
    let escape = html_escape::encode_quoted_attribute::<str>;
    let image = format!("<img src='{}' border='0' alt=''>", escape(image_url));
    if click_url.is_empty() {
        return image;
    }
    let target = Some(placement(visitor, "").target).filter(|target| !target.is_empty());
    let target = target.unwrap_or("_blank");
    format!("<a href='{}' target='{target}'>{image}</a>", escape(click_url))
}

/// What a tag with a single ad asks for: `what`, or one of `bannerid`, `campaignid`, `zoneid`.
pub fn requested(visitor: &Visitor) -> Vec<Part> {
    let what = visitor.param("what");
    if !what.is_empty() {
        return request::parse(what);
    }
    let names = [("bannerid", "bannerid"), ("campaignid", "campaignid"), ("zoneid", "zone")];
    names
        .into_iter()
        .find_map(|(param, name)| {
            Some(format!("{name}:{}", visitor.id(param).filter(|id| *id > 0)?))
        })
        .map(|what| request::parse(&what))
        .unwrap_or_default()
}

/// Address of the image of the ad that was served, for tags that can only show one. They want
/// nothing but images (`Wanted::Image`), so the ad has one if there is an ad.
pub fn image_address(app: &App, ad: Option<&Ad>) -> Option<String> {
    match ad.map(|ad| &ad.creative) {
        Some(Creative::Image(source)) => Some(Addresses::of(app).renderer(app).image_url(source)),
        _ => None,
    }
}
