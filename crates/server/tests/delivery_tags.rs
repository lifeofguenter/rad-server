//! Tags with their options, places without an ad, and ads that the catalog leaves out.

mod common;

use std::collections::BTreeMap;

use common::{Server, World, browser, eventually, run};
use reoxide_entity::enums::*;
use reoxide_entity::{ad_stat, banner, campaign, rule_set, zone};
use reoxide_server::settings::Settings;
use reqwest::header::{CONTENT_TYPE, LOCATION, SET_COOKIE};
use reqwest::{Client, StatusCode};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::{Value, json};

/// Reads the address after a marker, up to the closing quote, the way a browser would.
fn address(html: &str, marker: &str) -> String {
    let start = html.find(marker).unwrap_or_else(|| panic!("no {marker} in {html}"));
    let url = html[start..].split(['\'', '"']).next().unwrap();
    html_escape::decode_html_entities(url).into_owned()
}

async fn ads(server: &Server, client: &Client, query: &str) -> Value {
    let path = format!("/d/async.json?prefix=reoxide-0-&{query}");
    server.get(client, &path).await.json().await.unwrap()
}

async fn text(server: &Server, client: &Client, path: &str) -> String {
    server.get(client, path).await.text().await.unwrap()
}

/// Banner, zone, requests, impressions and clicks, whichever operation interval they fell into: one
/// can end between two requests of a test.
async fn stats(world: &World) -> Vec<(i64, i64, i64, i64, i64)> {
    let mut totals = BTreeMap::<_, (i64, i64, i64)>::new();
    for row in ad_stat::Entity::find().all(&world.db).await.unwrap() {
        let total = totals.entry((row.banner_id, row.zone_id)).or_default();
        *total = (total.0 + row.requests, total.1 + row.impressions, total.2 + row.clicks);
    }
    let rows = totals.into_iter();
    rows.map(|((banner, zone), (requests, views, clicks))| (banner, zone, requests, views, clicks))
        .collect()
}

async fn settings(world: &World, change: impl FnOnce(&mut Settings)) {
    let mut settings = Settings::default();
    change(&mut settings);
    settings.save(&world.db).await.unwrap();
}

struct Scene {
    agency: common::Agency,
    campaign: campaign::Model,
    banner: banner::Model,
    zone: zone::Model,
}

async fn scene(world: &World) -> Scene {
    let agency = world.agency().await;
    let campaign = world.campaign(&agency, 0).await;
    let banner = world.html_banner(&campaign, "<b>Sale</b>").await;
    let zone = world.zone(&agency).await;
    world.link(&banner, &zone).await;
    Scene { agency, campaign, banner, zone }
}

async fn change_banner(
    world: &World,
    banner: &banner::Model,
    change: impl FnOnce(&mut banner::ActiveModel),
) -> banner::Model {
    let mut row = banner.clone().into_active_model();
    change(&mut row);
    row.update(&world.db).await.unwrap()
}

fn rules(rules: Value) -> Rules {
    serde_json::from_value(rules).unwrap()
}

/// A crawler that the settings may ignore. Like `browser`, it does not follow redirects.
fn bot() -> Client {
    let no_redirects = reqwest::redirect::Policy::none();
    Client::builder().user_agent("ExampleBot/1.0").redirect(no_redirects).build().unwrap()
}

#[test]
fn requests_are_counted_for_zones_that_exist() {
    run(async |world| {
        let Scene { agency, banner, zone, .. } = scene(&world).await;
        let empty = world.zone(&agency).await;
        settings(&world, |settings| {
            settings.logging.requests = true;
            settings.logging.ignore_user_agents = vec!["examplebot".into()];
        })
        .await;
        let server = world.serve().await;
        let zones = format!("zones={}|{}|987654", zone.id, empty.id);
        ads(&server, &browser(), &zones).await;
        text(&server, &browser(), &format!("/d/ad.js?bannerid={}", banner.id)).await;
        ads(&server, &bot(), &zones).await;
        server.stop(&world).await;
        let expected =
            [(0, empty.id, 1, 0, 0), (banner.id, 0, 1, 0, 0), (banner.id, zone.id, 1, 0, 0)];
        assert_eq!(stats(&world).await, expected);
    });
}

#[test]
fn without_counted_impressions_an_ad_is_noted_as_seen_when_it_is_shown() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        change_banner(&world, &banner, |row| {
            row.kind = Set(BannerKind::ExternalImage);
            row.image_url = Set("https://cdn.example/a.png".into());
            row.total_cap = Set(2);
        })
        .await;
        settings(&world, |settings| settings.logging.impressions = false).await;
        let server = world.serve().await;
        let client = browser();
        let frame = format!("/d/frame?zoneid={}", zone.id);
        // Capping needs a viewer who keeps cookies, so the first request gets no capped ad.
        let first = text(&server, &client, &frame).await;
        assert!(!first.contains("cdn.example"), "{first}");
        assert!(!first.contains("/d/view"), "no beacon for a blank: {first}");
        let second = text(&server, &client, &frame).await;
        assert!(second.contains("<img src='https://cdn.example/a.png'"), "{second}");
        assert!(!second.contains("/d/view"), "no beacon for the ad: {second}");
        let image = server.get(&client, &format!("/d/image?zoneid={}", zone.id)).await;
        assert_eq!(image.headers()[LOCATION], "https://cdn.example/a.png");
        let capped = text(&server, &client, &frame).await;
        assert!(!capped.contains("cdn.example"), "seen twice: {capped}");
        server.stop(&world).await;
        assert_eq!(stats(&world).await, []);
    });
}

#[test]
fn image_tags_count_their_own_view() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        change_banner(&world, &banner, |row| {
            row.kind = Set(BannerKind::ExternalImage);
            row.image_url = Set("https://cdn.example/a.png".into());
            row.total_cap = Set(1);
        })
        .await;
        settings(&world, |settings| {
            settings.logging.ignore_user_agents = vec!["examplebot".into()]
        })
        .await;
        let server = world.serve().await;
        let client = browser();
        // A name longer than 32 letters is no name.
        let image = format!("/d/image?zoneid={}&n={}", zone.id, "a".repeat(33));
        for (round, location) in [(1, None), (2, Some("https://cdn.example/a.png")), (3, None)] {
            let response = server.get(&client, &image).await;
            let found = response.headers().get(LOCATION).map(|to| to.to_str().unwrap().to_owned());
            assert_eq!(found.as_deref(), location, "request {round}");
            if location.is_none() {
                assert_eq!(response.headers()[CONTENT_TYPE], "image/gif");
            } else {
                let cookies: Vec<_> = response.headers().get_all(SET_COOKIE).iter().collect();
                let remembered = format!("reoxide_n_default={}_{};", banner.id, zone.id);
                let is_remembered = |cookie: &&reqwest::header::HeaderValue| {
                    cookie.to_str().unwrap().starts_with(&remembered)
                };
                assert!(cookies.iter().any(is_remembered), "{cookies:?}");
            }
        }
        let response = server.get(&bot(), &image).await;
        assert_eq!(response.headers()[CONTENT_TYPE], "image/gif");
        server.stop(&world).await;
        assert_eq!(stats(&world).await, [(0, zone.id, 0, 2, 0), (banner.id, zone.id, 0, 1, 0)]);
    });
}

#[test]
fn secure_pages_only_get_ads_that_load_securely() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        change_banner(&world, &banner, |row| {
            row.html = Set("<img src='http://cdn.example/a.png'>".into());
        })
        .await;
        let server = world
            .serve_with(|options| {
                options.delivery_url = "https://ads.example".into();
                options.files_url = "https://files.example".into();
            })
            .await;
        for (page, width) in
            [("https%3A%2F%2Fnews.example%2F", 0), ("http%3A%2F%2Fnews.example%2F", 468), ("", 0)]
        {
            let shown = ads(&server, &browser(), &format!("zones={}&loc={page}", zone.id)).await;
            assert_eq!(shown["reoxide-0-0"]["width"], width, "{page}");
        }
        // Frames and popup windows are pages of the ad server, also on a page that is not secure.
        let page = "loc=http%3A%2F%2Fnews.example%2F";
        let frame = text(&server, &browser(), &format!("/d/frame?zoneid={}&{page}", zone.id)).await;
        assert!(!frame.contains("cdn.example"), "{frame}");
        let popup = format!("/d/popup.js?zoneid={}&{page}", zone.id);
        assert_eq!(text(&server, &browser(), &popup).await, "", "no window");
        server.stop(&world).await;
    });
}

#[test]
fn tags_without_an_ad_show_the_image_of_the_server_or_nothing() {
    run(async |world| {
        let Scene { banner, .. } = scene(&world).await;
        let client = browser();
        let missing = "bannerid=987654";
        let server = world.serve().await;
        assert_eq!(text(&server, &client, &format!("/d/ad.js?{missing}")).await, "");
        assert_eq!(text(&server, &client, &format!("/d/layer.js?{missing}")).await, "");
        // `what` says the same as the other parameters.
        let script = text(&server, &client, &format!("/d/ad.js?what=bannerid:{}", banner.id)).await;
        assert!(script.starts_with("document.write(\"\\u003ca href="), "{script}");
        assert!(script.contains("\\u003cb\\u003eSale\\u003c/b\\u003e"), "{script}");
        server.stop(&world).await;

        settings(&world, |settings| {
            settings.fallback.image_url = "https://img.example/any.png".into();
        })
        .await;
        let server = world.serve().await;
        let image = "\"\\u003cimg src='https://img.example/any.png' border='0' alt=''\\u003e\"";
        let script = text(&server, &client, &format!("/d/ad.js?{missing}")).await;
        assert_eq!(script, format!("document.write({image});\n"));
        let script = text(&server, &client, &format!("/d/layer.js?{missing}")).await;
        assert_eq!(script, format!("document.write({image});"));
        server.stop(&world).await;
    });
}

#[test]
fn script_tags_tell_the_next_tag_what_the_page_shows() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let server = world.serve().await;
        for tag in ["ad.js", "layer.js"] {
            let path = format!("/d/{tag}?zoneid={}&block=1", zone.id);
            let script = text(&server, &browser(), &path).await;
            let expected = format!("window.reoxidePage=\"b{}\";", banner.id);
            assert_eq!(script.lines().next(), Some(expected.as_str()), "{tag}");
        }
        server.stop(&world).await;
    });
}

#[test]
fn frames_take_the_size_of_their_ad_and_keep_its_links_if_asked() {
    run(async |world| {
        let Scene { agency, campaign, banner, zone } = scene(&world).await;
        let form = "<form action='https://shop.example/' target='_parent'>Sale</form>";
        change_banner(&world, &banner, |row| row.html = Set(form.into())).await;
        // Ads without a width or height take those of their zone.
        let mut unsized_zones = Vec::new();
        for (width, height) in [(0, 60), (300, 0)] {
            let small = world.html_banner(&campaign, "<i>small</i>").await;
            change_banner(&world, &small, |row| {
                row.width = Set(width);
                row.height = Set(height);
            })
            .await;
            let zone = world.zone(&agency).await;
            world.link(&small, &zone).await;
            unsized_zones.push(zone.id);
        }
        let server = world.serve().await;
        let client = browser();
        let frame = async |zone: i64, query: &str| {
            text(&server, &client, &format!("/d/frame?zoneid={zone}&{query}")).await
        };
        let resize =
            "<script>try{var f=window.frameElement;f.width=468;f.height=60}catch(e){}</script>";
        let page = frame(zone.id, "resize=1").await;
        assert!(page.contains(resize), "{page}");
        assert!(page.contains("target='_top'") && !page.contains("_parent"), "{page}");
        let page = frame(zone.id, "rewrite=0").await;
        assert!(!page.contains(resize) && page.contains("target='_parent'"), "{page}");
        for zone in &unsized_zones {
            let page = frame(*zone, "resize=1").await;
            assert!(page.contains("<i>small</i>") && !page.contains("frameElement"), "{page}");
        }

        let query = format!("zones=abc|{}|{}", unsized_zones[0], unsized_zones[1]);
        let shown = ads(&server, &client, &query).await;
        let sizes: Vec<_> = shown
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, ad)| (key.as_str(), ad["width"].as_i64(), ad["height"].as_i64()))
            .collect();
        let expected = [("reoxide-0-1", Some(468), Some(60)), ("reoxide-0-2", Some(300), Some(60))];
        assert_eq!(sizes, expected, "a zone that is no number is skipped");
        server.stop(&world).await;
    });
}

#[test]
fn a_page_can_place_the_ads_of_its_zones_itself() {
    run(async |world| {
        let Scene { zone, .. } = scene(&world).await;
        let server = world.serve().await;
        let path = format!("/d/page-ads.js?zones=top={0}|bad=abc|{0}|", zone.id);
        let response = server.get(&browser(), &path).await;
        assert_eq!(response.headers()[CONTENT_TYPE], "text/javascript; charset=utf-8");
        let script = response.text().await.unwrap();
        let lines: Vec<_> = script.lines().collect();
        assert_eq!(lines.len(), 3, "{script}");
        assert_eq!(lines[0], "window.reoxideOutput={};");
        let ad = "\\u003cb\\u003eSale\\u003c/b\\u003e";
        for (line, name) in [(lines[1], "top".to_owned()), (lines[2], zone.id.to_string())] {
            let start = format!("window.reoxideOutput[\"{name}\"]=\"\\u003ca href=");
            assert!(line.starts_with(&start) && line.contains(ad), "{script}");
        }
        server.stop(&world).await;
    });
}

#[test]
fn the_page_tag_loads_the_zones_that_are_part_of_a_page() {
    run(async |world| {
        let agency = world.agency().await;
        let mut ids = Vec::new();
        for kind in [
            ZoneKind::Banner,
            ZoneKind::Interstitial,
            ZoneKind::Popup,
            ZoneKind::Text,
            ZoneKind::Email,
            ZoneKind::VideoInline,
            ZoneKind::VideoOverlay,
        ] {
            let mut row = world.zone(&agency).await.into_active_model();
            row.kind = Set(kind);
            ids.push(row.update(&world.db).await.unwrap().id);
        }
        let server = world.serve().await;
        let path = format!("/d/page.js?id={}", agency.website.id);
        let script = text(&server, &browser(), &path).await;
        let loaded: Vec<i64> =
            ids.iter().copied().filter(|id| script.contains(&format!("\"{id}\":{id}"))).collect();
        assert_eq!(loaded, [ids[0], ids[1], ids[3]], "{script}");
        server.stop(&world).await;
    });
}

#[test]
fn ads_whose_rules_or_priority_cannot_be_used_are_not_delivered() {
    run(async |world| {
        let Scene { agency, campaign, banner, zone } = scene(&world).await;
        let broken =
            json!([{ "logical": "and", "type": "user_agent", "op": "matches", "value": "(" }]);
        let set = rule_set::ActiveModel {
            manager_id: Set(agency.manager.id),
            name: Set("Broken".into()),
            rules: Set(rules(broken.clone())),
            ..Default::default()
        };
        let set = set.insert(&world.db).await.unwrap();
        let in_set =
            json!([{ "logical": "and", "type": "rule_set", "op": "all_of", "ids": [set.id] }]);
        change_banner(&world, &banner, |row| row.rules = Set(rules(in_set))).await;
        let own = world.html_banner(&campaign, "<b>Own</b>").await;
        change_banner(&world, &own, |row| row.rules = Set(rules(broken))).await;
        // Priorities go from -2 to 10.
        let odd = world.campaign(&agency, 11).await;
        let odd = world.html_banner(&odd, "<b>Odd</b>").await;
        for banner in [&own, &odd] {
            world.link(banner, &zone).await;
        }
        let server = world.serve().await;
        let client = browser();
        for banner in [&banner, &own, &odd] {
            let page = text(&server, &client, &format!("/d/frame?bannerid={}", banner.id)).await;
            assert!(!page.contains("<b>"), "{}: {page}", banner.html);
        }
        let shown = ads(&server, &client, &format!("zones={}", zone.id)).await;
        assert_eq!(shown["reoxide-0-0"]["width"], 0);
        server.stop(&world).await;
    });
}

#[test]
fn rules_on_systems_go_by_what_a_chromium_browser_reports_to_the_async_tag() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let eleven = json!([{ "logical": "and", "type": "os", "name": "Windows", "op": "equal", "version": "11" }]);
        change_banner(&world, &banner, |row| row.rules = Set(rules(eleven))).await;
        let server = world.serve().await;
        // Chrome on Windows 11 says Windows NT 10.0, as it does on Windows 10.
        let agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like \
                     Gecko) Chrome/131.0.0.0 Safari/537.36";
        let client = Client::builder().user_agent(agent).build().unwrap();
        let width = async |hints: &str| {
            let shown = ads(&server, &client, &format!("zones={}&{hints}", zone.id)).await;
            shown["reoxide-0-0"]["width"].clone()
        };
        assert_eq!(width("").await, 0, "without hints it is Windows 10");
        assert_eq!(width("uap=Windows&uapv=10.0.0").await, 0, "Windows 10");
        assert_eq!(width("uap=Windows&uapv=15.0.0").await, 468, "Windows 11");
        assert_eq!(width("uap=macOS&uapv=15.0.0").await, 0, "hints of another system");
        server.stop(&world).await;
    });
}

#[test]
fn a_paused_banner_is_not_shown_anywhere() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        change_banner(&world, &banner, |row| row.status = Set(BannerStatus::Paused)).await;
        let server = world.serve().await;
        let client = browser();
        let popup = server.get(&client, &format!("/d/popup?bannerid={}", banner.id)).await;
        assert_eq!(popup.status(), StatusCode::NOT_FOUND);
        let page = text(&server, &client, &format!("/d/frame?bannerid={}", banner.id)).await;
        assert!(!page.contains("Sale"), "{page}");
        let shown = ads(&server, &client, &format!("zones={}", zone.id)).await;
        assert_eq!(shown["reoxide-0-0"]["width"], 0);
        server.stop(&world).await;
    });
}

#[test]
fn ads_can_be_for_viewers_whose_address_has_a_certain_name() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let local = json!([{ "logical": "and", "type": "client_domain", "op": "is", "value": "localhost" }]);
        change_banner(&world, &banner, |row| row.rules = Set(rules(local))).await;
        let zones = format!("zones={}", zone.id);
        let server = world.serve().await;
        let shown = ads(&server, &browser(), &zones).await;
        assert_eq!(shown["reoxide-0-0"]["width"], 0, "names are only looked up if wanted");
        server.stop(&world).await;

        settings(&world, |settings| settings.logging.reverse_lookup = true).await;
        let server = world.serve().await;
        // The first answer of the name server may come after the ad has been chosen.
        eventually(async || {
            let shown = ads(&server, &browser(), &zones).await;
            (shown["reoxide-0-0"]["width"] == 468).then_some(())
        })
        .await;
        server.stop(&world).await;
    });
}

#[test]
fn clicks_can_go_through_another_ad_server_first() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        change_banner(&world, &banner, |row| {
            row.kind = Set(BannerKind::ExternalImage);
            row.image_url = Set("https://cdn.example/a.png".into());
        })
        .await;
        let server = world.serve().await;
        let outer = "https://network.example/c?u=";
        let path =
            format!("/d/frame?zoneid={}&ct0=https%3A%2F%2Fnetwork.example%2Fc%3Fu%3D", zone.id);
        let page = text(&server, &browser(), &path).await;
        let click = url::Url::parse(&address(&page, outer)).unwrap();
        let ours = click.query_pairs().find(|(name, _)| name == "u").unwrap().1.into_owned();
        let expected = format!("{}/d/click?b={}&z={}&t=", server.url, banner.id, zone.id);
        assert!(ours.starts_with(&expected), "{ours}");
        server.stop(&world).await;
    });
}
