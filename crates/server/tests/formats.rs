//! Videos, uploaded files, popups and layers over HTTP.

mod common;

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use common::{World, browser, run};
use reoxide_entity::enums::*;
use reoxide_entity::{ad_stat, banner, campaign, video_stat, zone};
use reqwest::StatusCode;
use reqwest::header::ORIGIN;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::{Value, json};

/// The content of the first element whose start tag begins like this.
fn element(document: &str, tag: &str) -> String {
    let start = document.find(tag).unwrap_or_else(|| panic!("no {tag} in {document}"));
    let content = document[start..].split_once('>').unwrap().1;
    let name = tag.trim_start_matches('<').split(' ').next().unwrap();
    let content = content.split_once(&format!("</{name}>")).unwrap().0;
    content.replace("<![CDATA[", "").replace("]]>", "")
}

async fn video_banner(
    world: &World,
    campaign: &campaign::Model,
    kind: BannerKind,
    video: Value,
) -> banner::Model {
    let mut row = world.html_banner(campaign, "<b>overlay</b>").await.into_active_model();
    row.kind = Set(kind);
    row.alt = Set("My video".into());
    row.video = Set(Some(video));
    row.update(&world.db).await.unwrap()
}

async fn video_zone(world: &World, agency: &common::Agency) -> zone::Model {
    let mut row = world.zone(agency).await.into_active_model();
    row.kind = Set(ZoneKind::VideoInline);
    row.width = Set(None);
    row.height = Set(None);
    row.update(&world.db).await.unwrap()
}

/// Banner, zone, impressions and clicks, whichever operation interval they fell into: one can end
/// between two requests of a test.
async fn impressions(world: &World) -> Vec<(i64, i64, i64, i64)> {
    let mut totals = BTreeMap::<_, (i64, i64)>::new();
    for row in ad_stat::Entity::find().all(&world.db).await.unwrap() {
        let total = totals.entry((row.banner_id, row.zone_id)).or_default();
        *total = (total.0 + row.impressions, total.1 + row.clicks);
    }
    totals
        .into_iter()
        .map(|((banner, zone), (views, clicks))| (banner, zone, views, clicks))
        .collect()
}

/// How often each event of a video player came, in any operation interval.
async fn video_events(world: &World) -> Vec<(String, i64)> {
    let mut totals = BTreeMap::<_, i64>::new();
    for row in video_stat::Entity::find().all(&world.db).await.unwrap() {
        *totals.entry(row.event).or_default() += row.count;
    }
    totals.into_iter().collect()
}

#[test]
fn a_player_shows_a_video_and_reports_back() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let companion = world.html_banner(&campaign, "<i>companion</i>").await;
        let video = json!({
            "file_url": "https://cdn.example/ad.mp4",
            "duration_seconds": 30,
            "click_url": "https://shop.example/video?a=1&b=2",
            "impression_urls": ["https://pixel.example/?r={random}"],
            "companion_id": companion.id,
        });
        let banner = video_banner(&world, &campaign, BannerKind::VideoInline, video).await;
        let zone = video_zone(&world, &agency).await;
        world.link(&banner, &zone).await;
        let server = world.serve().await;
        let client = browser();

        let path = format!("{}/d/vast?zoneid={}&skipoffset=5", server.url, zone.id);
        let response =
            client.get(path).header(ORIGIN, "https://site.example").send().await.unwrap();
        assert_eq!(response.headers()["content-type"], "text/xml; charset=utf-8");
        assert_eq!(response.headers()["access-control-allow-origin"], "https://site.example");
        let document = response.text().await.unwrap();
        assert!(document.contains("<VAST version=\"3.0\">"), "{document}");
        assert!(document.contains("skipoffset=\"00:00:05\""));
        assert_eq!(element(&document, "<Duration"), "00:00:30");
        assert_eq!(element(&document, "<MediaFile "), "https://cdn.example/ad.mp4");
        let third_party = element(&document, "<Impression id=\"additional-1\"");
        assert!(third_party.starts_with("https://pixel.example/?r=") && !third_party.contains('{'));
        let html = element(&document, "<HTMLResource");
        assert!(html.contains("<i>companion</i>"));

        // Once for the video, and once for the companion when the player shows it.
        let view = element(&document, "<Impression id=\"primary\"");
        client.get(view).send().await.unwrap();
        let view = html.split("src='").nth(1).unwrap().split('\'').next().unwrap();
        let view = html_escape::decode_html_entities(view).into_owned();
        assert!(view.contains("/d/view?"));
        client.get(view).send().await.unwrap();
        let click = element(&document, "<ClickThrough");
        let response = client.get(click).send().await.unwrap();
        assert_eq!(response.headers()["location"], "https://shop.example/video?a=1&b=2");
        for name in ["start", "firstQuartile", "firstQuartile"] {
            let url = element(&document, &format!("<Tracking event=\"{name}\""));
            client.get(&url).send().await.unwrap();
        }
        let url = element(&document, "<Tracking event=\"complete\"");
        client.get(url.replace("e=complete", "e=midpoint")).send().await.unwrap();

        server.stop(&world).await;
        let expected = [(companion.id, 0, 1, 0), (banner.id, zone.id, 1, 1)];
        assert_eq!(impressions(&world).await, expected);
        let expected = [("firstquartile".to_owned(), 2), ("start".to_owned(), 1)];
        assert_eq!(video_events(&world).await, expected, "the forged event is ignored");
    });
}

#[test]
fn videos_and_pages_do_not_get_each_others_ads() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let html = world.html_banner(&campaign, "<b>html</b>").await;
        let video = json!({ "file_url": "https://cdn.example/ad.mp4" });
        let video = video_banner(&world, &campaign, BannerKind::VideoInline, video).await;
        let (page_zone, video_zone) =
            (world.zone(&agency).await, video_zone(&world, &agency).await);
        world.link(&video, &page_zone).await;
        world.link(&html, &video_zone).await;
        let server = world.serve().await;
        let client = browser();
        let vast = async |query: &str| {
            let response = server.get(&client, &format!("/d/vast?{query}")).await;
            response.text().await.unwrap()
        };
        assert!(!vast(&format!("zoneid={}", video_zone.id)).await.contains("<Ad"));
        assert!(!vast("zoneid=999").await.contains("<Ad"));
        assert!(vast(&format!("bannerid={}", video.id)).await.contains("<Ad"));
        let frame = server.get(&client, &format!("/d/frame?zoneid={}", page_zone.id)).await;
        let frame = frame.text().await.unwrap();
        assert!(frame.contains("/d/view?b=0&"), "nothing but a blank is counted: {frame}");
        server.stop(&world).await;
        let room = impressions(&world).await;
        assert_eq!(room, [(0, video_zone.id, 1, 0)], "an empty break is room for other ads");
    });
}

#[test]
fn a_break_plays_several_ads() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let zone = video_zone(&world, &agency).await;
        let mut ids = Vec::new();
        for file in ["a.mp4", "b.mp4"] {
            let video = json!({ "file_url": format!("https://cdn.example/{file}") });
            let banner = video_banner(&world, &campaign, BannerKind::VideoInline, video).await;
            world.link(&banner, &zone).await;
            ids.push(banner.id);
        }
        let server = world.serve().await;
        // Every place of the break is sold, unless the player wants no ad twice.
        let path = format!("/d/vast?zones=first={0}|second={0}|{0}", zone.id);
        let document = server.get(&browser(), &path).await.text().await.unwrap();
        for (index, place) in ["first", "second", &zone.id.to_string()].into_iter().enumerate() {
            let ad = format!("<Ad id=\"{place}\" sequence=\"{}\">", index + 1);
            assert!(document.contains(&ad), "{ad} in {document}");
        }
        let path = format!("/d/vast?zones={0}|{0}|{0}&block=1", zone.id);
        let document = server.get(&browser(), &path).await.text().await.unwrap();
        for id in ids {
            assert_eq!(
                document.matches(&format!("<Creative id=\"{id}\"")).count(),
                1,
                "{document}"
            );
        }
        assert!(document.contains("sequence=\"2\">") && !document.contains("sequence=\"3\">"));
        let path = format!("/d/vast?zones={0}|{0}&version=2", zone.id);
        let document = server.get(&browser(), &path).await.text().await.unwrap();
        assert!(document.contains("<VAST version=\"2.0\">"));
        server.stop(&world).await;
    });
}

#[test]
fn overlays_and_ads_of_other_networks() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let overlay = |overlay: Value| json!({ "overlay": overlay });
        let text = json!({
            "format": "text", "title": "New & shiny", "description": "Very", "call": "Buy"
        });
        let text = video_banner(&world, &campaign, BannerKind::VideoOverlay, overlay(text)).await;
        let html = overlay(json!({ "format": "html" }));
        let html = video_banner(&world, &campaign, BannerKind::VideoOverlay, html).await;
        let image = overlay(json!({ "format": "image" }));
        let image = video_banner(&world, &campaign, BannerKind::VideoOverlay, image).await;
        let mut row = html.clone().into_active_model();
        row.html =
            Set("<b data-zone='{zoneid}'>{topic}</b><a href='{clickurl_html}'>Buy</a><img src='{logurl_html}'>".into());
        row.update(&world.db).await.unwrap();
        let mut row = image.clone().into_active_model();
        row.file = Set("ab12.png".into());
        row.update(&world.db).await.unwrap();
        let network = json!({ "wrapped_url": "https://other.example/vast?id=1&cb={random}&on={pageurl}&t={topic_enc}" });
        let network = video_banner(&world, &campaign, BannerKind::VideoInline, network).await;
        let own = json!({ "file_url": "https://cdn.example/ad.mp4", "click_url": "https://shop.example/{section}" });
        let own = video_banner(&world, &campaign, BannerKind::VideoInline, own).await;
        // Nobody should see an ad that is not understood.
        let broken = json!({ "no_such_field": 1 });
        let broken = video_banner(&world, &campaign, BannerKind::VideoInline, broken).await;

        let server = world.serve().await;
        let client = browser();
        let page = "&loc=https%3A%2F%2Fnews.example%2Fa&topic=a%26b&section=a";
        let vast = async |id: i64| {
            let response = server.get(&client, &format!("/d/vast?bannerid={id}{page}")).await;
            response.text().await.unwrap()
        };
        let document = vast(text.id).await;
        assert!(element(&document, "<HTMLResource").contains("New &amp; shiny"));
        let click = client.get(element(&document, "<NonLinearClickThrough")).send().await.unwrap();
        assert_eq!(click.headers()["location"], "https://shop.example/landing");
        let document = vast(html.id).await;
        let shown = element(&document, "<HTMLResource");
        assert!(shown.starts_with("<b data-zone='0'>a&amp;b</b><a href='http"), "{shown}");
        let link =
            html_escape::decode_html_entities(shown.split('\'').nth(3).unwrap()).into_owned();
        assert_eq!(client.get(link).send().await.unwrap().status(), StatusCode::FOUND);
        assert!(!shown.contains("/d/view"), "the player already counts the view: {shown}");
        let document = vast(image.id).await;
        assert!(document.contains("<StaticResource creativeType=\"image/png\">"));
        assert_eq!(element(&document, "<StaticResource"), "http://files.example/ab12.png");

        let document = vast(network.id).await;
        let wrapped = element(&document, "<VASTAdTagURI");
        let (start, end) = wrapped.split_once("&on=").unwrap();
        assert!(start.starts_with("https://other.example/vast?id=1&cb=") && !start.contains('{'));
        assert_eq!(end, "https%3A%2F%2Fnews.example%2Fa&t=a%26b");
        let click = client.get(element(&document, "<ClickTracking")).send().await.unwrap();
        assert_eq!(click.status(), StatusCode::NO_CONTENT, "counted, but not followed");
        let click = element(&vast(own.id).await, "<ClickThrough");
        let click = client.get(click).send().await.unwrap();
        assert_eq!(click.headers()["location"], "https://shop.example/a");
        assert!(!vast(broken.id).await.contains("<Ad"));
        server.stop(&world).await;
        assert_eq!(impressions(&world).await.iter().map(|row| row.3).sum::<i64>(), 4);
    });
}

#[test]
fn popups_open_only_if_there_is_an_ad() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "<b>popup</b><i>{topic}</i>").await;
        let zone = world.zone(&agency).await;
        let empty = world.zone(&agency).await;
        world.link(&banner, &zone).await;
        let server = world.serve().await;
        let client = browser();
        let script = async |query: &str| {
            let response = server.get(&client, &format!("/d/popup.js?{query}")).await;
            response.text().await.unwrap()
        };
        assert_eq!(script(&format!("zoneid={}", empty.id)).await, "");
        let query =
            format!("zoneid={}&left=center&top=-20&delay=exit&timeout=7&topic=a%26b", zone.id);
        let script = script(&query).await;
        assert!(script.contains("\"left\":\"center\"") && script.contains("\"top\":-20"));
        assert!(script.contains("\"delay\":\"exit\"") && script.contains("\"width\":468"));
        let url = script.split("})(\"").nth(1).unwrap().split('"').next().unwrap();
        let page = client.get(url).send().await.unwrap().text().await.unwrap();
        assert!(page.contains("<b>popup</b><i>a&amp;b</i>") && page.contains("close()},7000"));
        let view = page.split("src='").nth(1).unwrap().split('\'').next().unwrap();
        client.get(html_escape::decode_html_entities(view).as_ref()).send().await.unwrap();
        server.stop(&world).await;
        assert_eq!(impressions(&world).await, [(banner.id, zone.id, 1, 0)]);
    });
}

#[test]
fn layers_take_only_valid_options() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "<b>layer</b>").await;
        let zone = world.zone(&agency).await;
        world.link(&banner, &zone).await;
        let server = world.serve().await;
        let query = "layerstyle=simple&align=center&valign=nowhere&backcolor=red;&bordercolor=00ff00\
                     &closetime=x&closetext=</script><script>alert(1)</script>";
        let path = format!("/d/layer.js?zoneid={}&{query}", zone.id);
        let script = server.get(&browser(), &path).await.text().await.unwrap();
        assert!(script.contains("\"style\":\"simple\"") && script.contains("\"align\":\"center\""));
        assert!(script.contains("\"valign\":\"top\"") && script.contains("\"closeAfter\":0"));
        assert!(script.contains("\"background\":\"#FFFFFF\"") && script.contains("\"#00ff00\""));
        assert!(!script.contains("<script>") && !script.contains("<b>"));
        server.stop(&world).await;
    });
}

#[test]
fn campaigns_that_ended_are_not_shown_between_runs() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let mut row = campaign.clone().into_active_model();
        let end: DateTime<Utc> = Utc::now() - chrono::Duration::seconds(1);
        row.ends_at = Set(Some(end));
        row.update(&world.db).await.unwrap();
        let banner = world.html_banner(&campaign, "<b>late</b>").await;
        let zone = world.zone(&agency).await;
        world.link(&banner, &zone).await;
        let server = world.serve().await;
        let path = format!("/d/frame?zoneid={}", zone.id);
        let page = server.get(&browser(), &path).await.text().await.unwrap();
        assert!(!page.contains("late"));
        server.stop(&world).await;
    });
}

#[test]
fn layers_follow_their_options() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let mut row = world.html_banner(&campaign, "<b>layer</b>").await.into_active_model();
        row.alt = Set("Sale".into());
        let banner = row.update(&world.db).await.unwrap();
        let mut row = world.html_banner(&campaign, "<b>quiet</b>").await.into_active_model();
        row.alt = Set("Quiet".into());
        row.click_url = Set(String::new());
        let quiet = row.update(&world.db).await.unwrap();
        let (zone, other) = (world.zone(&agency).await, world.zone(&agency).await);
        world.link(&banner, &zone).await;
        world.link(&quiet, &other).await;
        let server = world.serve().await;
        let layer = async |zone: i64, query: &str| {
            let path = format!("/d/layer.js?zoneid={zone}&{query}");
            server.get(&browser(), &path).await.text().await.unwrap()
        };
        let script = layer(zone.id, "lmargin=5&rmargin=0&nobg=1&noborder=1").await;
        for option in [
            "\"marginLeft\":5",
            "\"marginRight\":null",
            "\"background\":\"\"",
            "\"border\":\"\"",
            "\"alt\":\"Sale\"",
        ] {
            assert!(script.contains(option), "{option} in {script}");
        }
        // Without a destination, there is nothing to say where it leads.
        let script = layer(other.id, "").await;
        assert!(script.contains("\"alt\":\"\""), "{script}");
        assert!(script.contains("\"background\":\"#FFFFFF\""), "{script}");
        server.stop(&world).await;
    });
}

#[test]
fn players_get_overlays_of_the_standard_size_and_only_views_that_count() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let mut ids = Vec::new();
        for (width, height) in [(0, 60), (300, 0)] {
            let video = json!({
                "overlay": { "format": "html" },
                "impression_urls": ["https://pixel.example/a"],
            });
            let banner = video_banner(&world, &campaign, BannerKind::VideoOverlay, video).await;
            let mut row = banner.into_active_model();
            row.width = Set(width);
            row.height = Set(height);
            ids.push(row.update(&world.db).await.unwrap().id);
        }
        let mut settings = reoxide_server::settings::Settings::default();
        settings.logging.impressions = false;
        settings.save(&world.db).await.unwrap();
        let server = world.serve().await;
        for id in ids {
            let path = format!("/d/vast?bannerid={id}");
            let document = server.get(&browser(), &path).await.text().await.unwrap();
            assert!(document.contains("<NonLinear width=\"600\" height=\"40\""), "{document}");
            // The other ad server still counts its own.
            let first = element(&document, "<Impression id=\"primary\"");
            assert_eq!(first, "https://pixel.example/a");
            assert!(!document.contains("/d/view"), "{document}");
        }
        server.stop(&world).await;
    });
}
