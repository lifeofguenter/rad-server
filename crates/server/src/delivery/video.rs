//! Ads for video players.

use std::sync::Arc;

use axum::extract::State;
use axum::http::HeaderValue;
use axum::response::{IntoResponse, Response};
use reoxide_core::deliver::Wanted;
use reoxide_core::model::{Ad, Creative};
use reoxide_core::render::{Placement, Renderer};
use reoxide_core::request::{self, Part};
use reoxide_core::signing::is_safe_destination;
use reoxide_core::vast::{
    self, Companion, Entry, OVERLAY_SIZE, Overlay, OverlayMarkup, Resource, Version,
};

use super::serve::{Addresses, Served, Server, placement, random, requested};
use super::tags::{allow_origin, no_store};
use super::visitor::Visitor;
use crate::app::App;

/// Ads of one break. Players rarely show more.
const MAX_ADS: usize = 20;

/// One ad for `zoneid`, or one for each of `zones`, which all play in the same break. Zones can
/// have a name, as in `pre-roll=5|mid-roll=6`.
pub async fn vast(State(app): State<Arc<App>>, mut visitor: Visitor) -> Response {
    let version = match visitor.param("version") {
        "2" | "2.0" => Version::V2,
        _ => Version::V3,
    };
    let zones: Vec<(String, Vec<Part>)> = match visitor.param("zones") {
        "" => vec![(String::new(), requested(&visitor))],
        zones => zones
            .split('|')
            .filter_map(|zone| {
                let (name, id) = zone.rsplit_once('=').unwrap_or((zone, zone));
                Some((name.to_owned(), vec![Part::Zone(id.parse().ok()?)]))
            })
            .take(MAX_ADS)
            .collect(),
    };
    let origin = visitor.origin.clone();
    let skip = visitor.id("skipoffset").and_then(|seconds| u32::try_from(seconds).ok());
    let mut server = Server::new(&app, &mut visitor);
    let mut ads = Vec::new();
    for (place, parts) in zones {
        server.wanted = Wanted::Video;
        let served = server.serve(&parts);
        let Some(ad) = served.ad.clone() else { continue };
        let Creative::Video { video, .. } = &ad.creative else { continue };
        let companion = video.companion_id.map(|id| {
            server.wanted = Wanted::Page;
            server.serve(&request::parse(&format!("bannerid:{id}")))
        });
        ads.push((place, served, companion));
    }
    let random = random();
    let addresses = Addresses::of(&app);
    let renderer = addresses.renderer(&app);
    let prepared: Vec<_> = ads
        .iter()
        .filter_map(|(place, served, companion)| {
            let ad = served.ad.as_deref()?;
            let Creative::Video { video, video_file, .. } = &ad.creative else { return None };
            let mut video = video.clone();
            // The tag knows its player better than the banner does.
            if let Some(skip) = skip.filter(|seconds| *seconds > 0) {
                video.skip_after_seconds = Some(skip);
            }
            let placement = Placement {
                zone_id: served.zone.as_ref().map_or(0, |zone| zone.id),
                website_id: served.zone.as_ref().map_or(0, |zone| zone.website_id),
                ..placement(server.visitor, &random)
            };
            // Other ad servers want to know the page and a random number, for example.
            let others = video.impression_urls.iter_mut();
            let files = video.alternatives.iter_mut().map(|file| &mut file.url);
            let own = [&mut video.wrapped_url, &mut video.file_url].into_iter();
            for url in own.chain(others).chain(files) {
                *url = renderer.expand_url(ad, &placement, url);
            }
            if !video_file.is_empty() {
                video.file_url = renderer.file_url(video_file);
                video.media_type = media_type(video_file);
            }
            Some((place, ad, video, placement, served, companion.as_ref()))
        })
        .collect();
    let entries: Vec<Entry> = prepared
        .iter()
        .map(|(place, ad, video, placement, served, companion)| {
            let place = if place.is_empty() { ad.id.to_string() } else { place.to_string() };
            Entry { place, ..entry(&renderer, ad, video, placement, served, *companion) }
        })
        .collect();
    let counts = server.visitor.snapshot.settings.logging.impressions;
    let entries = entries.into_iter().map(|mut entry| {
        if !counts {
            entry.impression_urls.remove(0);
        }
        entry
    });
    let document = vast::document(&entries.collect::<Vec<_>>(), version);
    let mut headers = no_store(HeaderValue::from_static("text/xml; charset=utf-8"));
    server.finish(&mut headers).await;
    allow_origin(origin, &mut headers);
    (headers, document).into_response()
}

/// Uploaded files are named by what is in them.
fn media_type(file: &str) -> String {
    mime_guess::from_path(file).first_or_octet_stream().to_string()
}

fn entry<'a>(
    renderer: &Renderer,
    ad: &'a Ad,
    video: &'a vast::Video,
    placement: &Placement,
    served: &Served,
    companion: Option<&Served>,
) -> Entry<'a> {
    let click_url = if !video.wrapped_url.is_empty() {
        // The other ad server knows where the click leads, this one only counts it.
        Some(format!("{}&trackonly=1", renderer.click_url(ad, placement, None)))
    } else {
        let destination = renderer.expand_url(ad, placement, &video.click_url);
        is_safe_destination(&destination)
            .then(|| renderer.click_url(ad, placement, Some(&video.click_url)))
    };
    Entry {
        ad_id: ad.id,
        place: String::new(),
        title: &ad.alt,
        video: Some(video),
        impression_urls: [&served.log_url]
            .into_iter()
            .chain(&video.impression_urls)
            .cloned()
            .collect(),
        click_url,
        event_urls: vast::event_names()
            .map(|name| (name, renderer.event_url(ad.id, name, placement)))
            .collect(),
        overlay: overlay(renderer, ad, video, placement, served),
        companion: companion.and_then(|served| {
            let ad = served.ad.as_deref()?;
            let html = served.html.clone();
            Some(Companion { width: ad.width, height: ad.height, html })
        }),
    }
}

fn overlay(
    renderer: &Renderer,
    ad: &Ad,
    video: &vast::Video,
    placement: &Placement,
    served: &Served,
) -> Option<OverlayMarkup> {
    let Creative::Video { file, html, .. } = &ad.creative else { return None };
    let resource = match video.overlay.as_ref()? {
        Overlay::Text { title, description, call } => {
            Resource::Html(Overlay::text_html(title, description, call))
        }
        Overlay::Html => Resource::Html(renderer.expand_html(ad, placement, html)),
        Overlay::Image => {
            Resource::Image { url: renderer.file_url(file), media_type: media_type(file) }
        }
    };
    let has_size = ad.width > 0 && ad.height > 0;
    let (width, height) = if has_size { (ad.width, ad.height) } else { OVERLAY_SIZE };
    let click_url = (!ad.click_url.is_empty()).then(|| served.click_url.clone());
    Some(OverlayMarkup { width, height, resource, click_url })
}
