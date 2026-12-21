//! Ads over HTTP, the way pages and browsers ask for them.

mod common;

use std::collections::BTreeMap;

use common::{Server, World, browser, eventually, run};
use reoxide_entity::enums::*;
use reoxide_entity::{
    account_preference, ad_stat, banner, campaign, campaign_tracker, conversion, conversion_value,
    tracker, tracker_variable, zone,
};
use reqwest::{Client, StatusCode};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::Value;

/// Reads the address after a marker, up to the closing quote, the way a browser would.
fn address(html: &str, marker: &str) -> String {
    let start = html.find(marker).unwrap_or_else(|| panic!("no {marker} in {html}"));
    let url = html[start..].split(['\'', '"']).next().unwrap();
    html_escape::decode_html_entities(url).into_owned()
}

async fn ads(server: &Server, client: &Client, zones: &str) -> Value {
    let path = format!("/d/async.json?zones={zones}&prefix=reoxide-0-");
    server.get(client, &path).await.json().await.unwrap()
}

async fn view(server: &Server, client: &Client, html: &str) {
    let url = address(html, &format!("{}/d/view", server.url));
    let response = client.get(url).send().await.unwrap();
    assert_eq!(response.headers()["content-type"], "image/gif");
}

/// Banner, zone, impressions and clicks, whichever operation interval they fell into: one can end
/// between two requests of a test.
async fn totals(world: &World) -> Vec<(i64, i64, i64, i64)> {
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

struct Scene {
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
    Scene { campaign, banner, zone }
}

#[test]
fn ads_stay_away_from_the_host_of_the_admin() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let server = world
            .serve_with(|options| options.admin_url = Some("https://admin.example".into()))
            .await;
        let client = browser();
        let status = async |host: &str, path: &str| {
            let request = client.get(format!("{}{path}", server.url)).header("host", host);
            request.send().await.unwrap().status().as_u16()
        };
        let frame = format!("/d/frame?zoneid={}", zone.id);
        let popup = format!("/d/popup?bannerid={}", banner.id);
        // A script in an ad could do there whatever the administrator may do.
        for path in [&frame, &popup, &format!("/d/vast?zoneid={}", zone.id)] {
            assert_eq!(status("admin.example", path).await, 404, "{path}");
            assert_eq!(status("ADMIN.example", path).await, 404, "{path}");
        }
        assert_eq!(status("ads.example", &frame).await, 200);
        assert_eq!(status("ads.example", &popup).await, 200);
        assert_eq!(status("admin.example", "/api/session").await, 401, "the admin is there");
        assert_eq!(status("ads.example", "/api/session").await, 404, "and nowhere else");
        server.stop(&world).await;
    });
}

#[test]
fn an_ad_is_shown_counted_and_clicked() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let server = world.serve().await;
        let client = browser();

        let ads = ads(&server, &client, &zone.id.to_string()).await;
        let ad = &ads["reoxide-0-0"];
        assert_eq!((ad["width"].as_i64(), ad["height"].as_i64()), (Some(468), Some(60)));
        let html = ad["html"].as_str().unwrap();
        assert!(html.contains("<b>Sale</b>"));
        view(&server, &client, html).await;

        let click = client.get(address(html, &format!("{}/d/click", server.url)));
        let response = click.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()["location"], "https://shop.example/landing");

        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, zone.id, 1, 1)]);
    });
}

#[test]
fn forged_views_and_redirects_are_refused() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let server = world.serve().await;
        let client = browser();
        let ids = format!("b={}&z={}&t=1", banner.id, zone.id);

        server.get(&client, &format!("/d/view?{ids}&s=forged")).await;
        let evil = format!("/d/click?{ids}&s=forged&u=https%3A%2F%2Fevil.example%2F");
        let response = server.get(&client, &evil).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(response.headers().get("location").is_none());

        // Moving a signature to another destination must not work either.
        let shown = ads(&server, &client, &zone.id.to_string()).await;
        let html = shown["reoxide-0-0"]["html"].as_str().unwrap();
        let click = address(html, &format!("{}/d/click", server.url));
        let response = client.get(format!("{click}&u=https%3A%2F%2Fevil.example%2F")).send().await;
        assert_eq!(response.unwrap().status(), StatusCode::FORBIDDEN);

        server.stop(&world).await;
        assert!(totals(&world).await.is_empty());
    });
}

#[test]
fn a_capped_ad_gives_way_after_its_last_view() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let mut capped = banner.clone().into_active_model();
        capped.total_cap = Set(2);
        capped.update(&world.db).await.unwrap();
        let server = world.serve().await;
        let client = browser();
        let zones = zone.id.to_string();

        let html = |ads: Value| ads["reoxide-0-0"]["html"].as_str().unwrap().to_owned();
        // Capping needs a viewer who keeps cookies, so the first request gets no capped ad.
        let first = html(ads(&server, &client, &zones).await);
        assert!(!first.contains("Sale"));
        view(&server, &client, &first).await;
        for _ in 0..2 {
            let shown = html(ads(&server, &client, &zones).await);
            assert!(shown.contains("Sale"));
            view(&server, &client, &shown).await;
        }
        assert!(!html(ads(&server, &client, &zones).await).contains("Sale"));

        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(0, zone.id, 1, 0), (banner.id, zone.id, 2, 0)]);
    });
}

#[test]
fn ads_that_stopped_are_neither_counted_nor_followed() {
    run(async |world| {
        let Scene { campaign, zone, .. } = scene(&world).await;
        let client = browser();
        let server = world.serve().await;
        let shown = ads(&server, &client, &zone.id.to_string()).await;
        let html = shown["reoxide-0-0"]["html"].as_str().unwrap().to_owned();

        let mut paused = campaign.into_active_model();
        paused.status = Set(CampaignStatus::Paused);
        paused.update(&world.db).await.unwrap();
        let _: i64 = redis::AsyncCommands::incr(&mut world.redis.clone(), "{reoxide}:version", 1)
            .await
            .unwrap();
        // The server picks up changes on its own.
        eventually(async || {
            let shown = ads(&server, &client, &zone.id.to_string()).await;
            (shown["reoxide-0-0"]["width"] == 0).then_some(())
        })
        .await;
        view(&server, &client, &html).await;
        let click = client.get(address(&html, &format!("{}/d/click", server.url)));
        assert_eq!(click.send().await.unwrap().status(), StatusCode::NOT_FOUND);

        server.stop(&world).await;
        assert!(totals(&world).await.is_empty());
    });
}

#[test]
fn image_tags_redirect_and_remember_their_ad() {
    run(async |world| {
        let Scene { campaign, zone, .. } = scene(&world).await;
        let image = banner::ActiveModel {
            campaign_id: Set(campaign.id),
            kind: Set(BannerKind::ExternalImage),
            name: Set("Image".into()),
            status: Set(BannerStatus::Running),
            image_url: Set("https://cdn.example/a.png".into()),
            click_url: Set("https://shop.example/?z={zoneid}".into()),
            ..Default::default()
        };
        let image = image.insert(&world.db).await.unwrap();
        world.link(&image, &zone).await;
        let server = world.serve().await;
        let client = browser();

        let response = server.get(&client, &format!("/d/image?zoneid={}&n=a1", zone.id)).await;
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()["location"], "https://cdn.example/a.png");
        let response = server.get(&client, "/d/click?n=a1&ref=mail").await;
        assert_eq!(
            response.headers()["location"],
            format!("https://shop.example/?z={}&ref=mail", zone.id)
        );
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(image.id, zone.id, 1, 1)]);
    });
}

#[test]
fn nobody_pays_for_a_guessed_click() {
    run(async |world| {
        let Scene { campaign, banner, zone } = scene(&world).await;
        let only = world.zone(&world.agency().await).await;
        world.link(&banner, &only).await;
        let second = world.html_banner(&campaign, "second").await;
        world.link(&second, &zone).await;
        let server = world.serve().await;
        let click = async |query: String, cookie: &str| {
            let request = browser().get(format!("{}/d/click?{query}", server.url));
            request.header("cookie", cookie).send().await.unwrap()
        };
        // Without its cookie, nobody knows which of the two ads the image showed.
        let response = click(format!("zoneid={}&n=a1", zone.id), "").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let response = click(format!("zoneid={}&n=a1", only.id), "").await;
        assert_eq!(response.headers()["location"], "https://shop.example/landing");

        // Zones nobody has ever heard of do not get statistics.
        click(format!("bannerid={}&zoneid=987654", banner.id), "").await;
        click("n=a2".into(), &format!("reoxide_n_a2={}_987655", banner.id)).await;
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, 0, 0, 2), (banner.id, only.id, 0, 1)]);
    });
}

#[test]
fn addresses_may_contain_any_letters() {
    run(async |world| {
        let Scene { campaign, banner, zone } = scene(&world).await;
        let mut row = banner.into_active_model();
        row.kind = Set(BannerKind::ExternalImage);
        row.image_url = Set("https://cdn.example/höst.png".into());
        row.click_url = Set("https://shop.example/köp?färg=blå".into());
        let banner = row.update(&world.db).await.unwrap();
        assert_eq!(banner.campaign_id, campaign.id);
        let server = world.serve().await;
        let client = browser();
        let response = server.get(&client, &format!("/d/image?zoneid={}&n=a1", zone.id)).await;
        assert_eq!(response.status(), StatusCode::FOUND);
        assert_eq!(response.headers()["location"], "https://cdn.example/h%C3%B6st.png");
        let response = server.get(&client, "/d/click?n=a1").await;
        assert_eq!(response.status(), StatusCode::FOUND);
        let expected = "https://shop.example/k%C3%B6p?f%C3%A4rg=bl%C3%A5";
        assert_eq!(response.headers()["location"], expected);
        server.stop(&world).await;
    });
}

#[test]
fn clicks_lead_to_phones_apps_and_addresses_of_the_page() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let client = browser();
        for (destination, query, location) in [
            ("tel:+4612345678", "&lang=sv", Some("tel:+4612345678")),
            ("myapp://offer/5", "", Some("myapp://offer/5")),
            // The page fills in the rest of an address, but does not decide whose it is.
            ("{landing}", "&landing=https%3A%2F%2Fshop.example%2Fa%2Fb", None),
            (
                "https://shop.example/{topic}/",
                "&topic=men%2Fshoes",
                Some("https://shop.example/men/shoes/"),
            ),
            ("{landing}", "&landing=javascript%3Aalert(1)", None),
            ("{landing}", "", None),
        ] {
            let mut row = banner.clone().into_active_model();
            row.kind = Set(BannerKind::Text);
            row.body = Set("Call us".into());
            row.click_url = Set(destination.into());
            row.update(&world.db).await.unwrap();
            let server = world.serve().await;
            let path = format!("/d/frame?zoneid={}{query}", zone.id);
            let shown = server.get(&client, &path).await.text().await.unwrap();
            let click = address(&shown, &format!("{}/d/click", server.url));
            // Banners can be forms that are posted to the click URL.
            for request in [client.get(&click), client.post(&click)] {
                let response = request.send().await.unwrap();
                let found = response.headers().get("location").map(|to| to.to_str().unwrap());
                assert_eq!(found, location, "{destination} {query}");
            }
            server.stop(&world).await;
        }
        assert_eq!(totals(&world).await, [(banner.id, zone.id, 0, 12)]);
    });
}

#[test]
fn an_address_without_a_signature_stays_at_the_shop() {
    run(async |world| {
        let Scene { banner, .. } = scene(&world).await;
        let client = browser();
        for validity in [0, 3600] {
            let mut settings = reoxide_server::settings::Settings::default();
            settings.delivery.click_url_validity = validity;
            settings.save(&world.db).await.unwrap();
            for (destination, query, location) in [
                ("{landing}", "landing=https://evil.example/", None),
                ("{landing}", "landing=myapp://evil", None),
                ("https://{host}/", "host=evil.example", None),
                ("https://shop.example{path}", "path=@evil.example/", None),
                ("https://shop.example{path}", "path=.evil.example/", None),
                ("https://shop.example{path}", "path=:8443/", None),
                ("https://shop.example{pageurl}", "loc=.evil.example", None),
                ("tel:{number}", "number=666", None),
                ("tel:+4612345678", "", Some("tel:+4612345678")),
                (
                    "https://shop.example/{topic}/?topic={topic_enc}&s={source}",
                    "topic=men/shoes&source=may",
                    Some("https://shop.example/men/shoes/?topic=men%2Fshoes&s=may"),
                ),
            ] {
                let mut row = banner.clone().into_active_model();
                row.click_url = Set(destination.into());
                row.update(&world.db).await.unwrap();
                let server = world.serve().await;
                let path = format!("/d/click?bannerid={}&n=x&{query}", banner.id);
                let response = server.get(&client, &path).await;
                let found = response.headers().get("location").map(|to| to.to_str().unwrap());
                assert_eq!(found, location, "{destination} {query}");
                server.stop(&world).await;
            }
        }
    });
}

#[test]
fn a_form_takes_its_fields_to_the_shop() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let mut row = banner.clone().into_active_model();
        row.html = Set("<form method='post' action='{clickurl_html}'></form>".into());
        row.click_url = Set("https://shop.example/search?lang=sv".into());
        row.update(&world.db).await.unwrap();
        let server = world.serve().await;
        let client = browser();
        let html = server.get(&client, &format!("/d/frame?zoneid={}", zone.id)).await;
        let click = address(&html.text().await.unwrap(), &format!("{}/d/click", server.url));
        let post = async |kind: &str, fields: String| {
            let request = client.post(&click).header("content-type", kind).body(fields);
            request.send().await.unwrap()
        };
        const FORM: &str = "application/x-www-form-urlencoded";
        // The shop keeps its own values, and ours stay here.
        let fields = "q=red+shoes&size=m&size=l&lang=de&b=1&u=https://evil.example";
        let response = post(FORM, fields.into()).await;
        let expected = "https://shop.example/search?lang=sv&q=red+shoes&size=m&size=l";
        assert_eq!(response.headers()["location"], expected);
        let response = post("text/plain", "q=shoes".into()).await;
        assert_eq!(response.headers()["location"], "https://shop.example/search?lang=sv");
        let response = post(FORM, format!("q={}", "x".repeat(20_000))).await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, zone.id, 0, 2)]);
    });
}

#[test]
fn a_frame_that_reloads_remembers_its_page() {
    run(async |world| {
        let Scene { zone, .. } = scene(&world).await;
        let server = world.serve().await;
        let path = format!("{}/d/frame?zoneid={}&refresh=30&source=a%26b", server.url, zone.id);
        let refresh = async |request: reqwest::RequestBuilder| {
            let html = request.send().await.unwrap().text().await.unwrap();
            let content = html.split("content=\"").nth(1).unwrap().split('"').next().unwrap();
            html_escape::decode_html_entities(content).into_owned()
        };
        let page = "https://news.example/sport?id=7";
        let first = refresh(browser().get(&path).header("referer", page)).await;
        let (seconds, again) = first.split_once(";url=").unwrap();
        assert_eq!(seconds, "30");
        let again = url::Url::parse(&path).unwrap().join(again).unwrap();
        let value = |name: &str| {
            again.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned())
        };
        assert_eq!(value("loc").as_deref(), Some(page));
        assert_eq!(value("source").as_deref(), Some("a&b"));
        assert_eq!(value("zoneid"), Some(zone.id.to_string()));
        // The frame now names itself as the page it comes from.
        let second = refresh(browser().get(again.clone()).header("referer", again.as_str())).await;
        assert_eq!(second, first);
        server.stop(&world).await;
    });
}

#[test]
fn parameters_of_the_page_tag_are_for_every_zone() {
    run(async |world| {
        let Scene { zone, .. } = scene(&world).await;
        let server = world.serve().await;
        let path = format!("/d/page.js?id={}&block=1&topic=%22%3C%2Fscript%3E", zone.website_id);
        let script = server.get(&browser(), &path).await.text().await.unwrap();
        assert!(script.contains("[\"block\",\"1\"]"), "{script}");
        assert!(script.contains("[\"topic\",\"\\\"\\u003c/script\\u003e\"]"), "{script}");
        assert!(!script.contains("[\"id\"") && !script.contains("__EXTRA__"), "{script}");
        server.stop(&world).await;
    });
}

#[test]
fn addresses_are_only_signed_for_what_belongs_together() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world).await;
        let other = world.zone(&world.agency().await).await;
        let mut settings = reoxide_server::settings::Settings::default();
        settings.delivery.click_url_validity = 60;
        settings.save(&world.db).await.unwrap();
        let server = world.serve().await;
        let client = browser();
        let popup = async |zone: i64| {
            let path = format!("/d/popup?bannerid={}&zoneid={zone}", banner.id);
            server.get(&client, &path).await
        };
        assert_eq!(popup(zone.id).await.status(), StatusCode::OK);
        assert_eq!(popup(other.id).await.status(), StatusCode::NOT_FOUND);

        // The name of an image does not stand in for a signature that has expired.
        let path = format!("/d/click?b={}&z={}", banner.id, zone.id);
        assert_eq!(server.get(&client, &path).await.status(), StatusCode::FORBIDDEN);
        let renewed = server.get(&client, &format!("{path}&n=x")).await;
        assert_eq!(renewed.status(), StatusCode::NOT_FOUND);
        let shown = ads(&server, &client, &zone.id.to_string()).await;
        let html = shown["reoxide-0-0"]["html"].as_str().unwrap();
        let signed = client.get(address(html, &format!("{}/d/click", server.url)));
        assert_eq!(signed.send().await.unwrap().status(), StatusCode::FOUND);
        server.stop(&world).await;
    });
}

#[test]
fn only_wanted_pages_and_visitors_count() {
    run(async |world| {
        let Scene { zone, .. } = scene(&world).await;
        let mut settings = reoxide_server::settings::Settings::default();
        settings.logging.ignore_user_agents = vec!["examplebot".into()];
        settings.save(&world.db).await.unwrap();
        let server = world.serve().await;
        let bot = Client::builder().user_agent("ExampleBot/1.0").build().unwrap();
        let shown = ads(&server, &bot, &zone.id.to_string()).await;
        view(&server, &bot, shown["reoxide-0-0"]["html"].as_str().unwrap()).await;
        server.stop(&world).await;
        assert!(totals(&world).await.is_empty());
    });
}

#[test]
fn places_without_an_ad_show_what_was_chosen_for_them() {
    run(async |world| {
        let mut settings = reoxide_server::settings::Settings::default();
        settings.fallback.image_url = "https://img.example/any.png".into();
        settings.fallback.unknown_zone_html = "<i>unknown</i>".into();
        settings.fallback.paused_account_html = "<i>paused</i>".into();
        settings.fallback.inactive_account_html = "<i>inactive</i>".into();
        settings.save(&world.db).await.unwrap();

        let empty = world.zone(&world.agency().await).await;
        let own = world.agency().await;
        for (name, value) in [
            ("default_banner_image_url", "https://img.example/own.png"),
            ("default_banner_destination_url", "https://shop.example/?a=1&b=2"),
        ] {
            let row = account_preference::ActiveModel {
                account_id: Set(own.manager.account_id),
                name: Set(name.into()),
                value: Set(value.into()),
            };
            account_preference::Entity::insert(row)
                .exec_without_returning(&world.db)
                .await
                .unwrap();
        }
        let own = world.zone(&own).await;
        let mut stopped = Vec::new();
        for status in [ManagerStatus::Paused, ManagerStatus::Inactive] {
            let agency = world.agency().await;
            let campaign = world.campaign(&agency, 0).await;
            let banner = world.html_banner(&campaign, "never").await;
            let zone = world.zone(&agency).await;
            world.link(&banner, &zone).await;
            let mut manager = agency.manager.into_active_model();
            manager.status = Set(status);
            manager.update(&world.db).await.unwrap();
            stopped.push(zone.id);
        }

        let server = world.serve().await;
        let client = browser();
        let expected = [
            (empty.id, "<img src='https://img.example/any.png'"),
            (own.id, "<a href='https://shop.example/?a=1&amp;b=2' target='_blank'>"),
            (own.id, "<img src='https://img.example/own.png'"),
            (stopped[0], "<i>paused</i>"),
            (stopped[1], "<i>inactive</i>"),
            (999_999, "<i>unknown</i>"),
        ];
        for (zone, code) in expected {
            let shown = ads(&server, &client, &zone.to_string()).await;
            let html = shown["reoxide-0-0"]["html"].as_str().unwrap();
            assert!(html.contains(code), "{code} in {html}");
            assert!(!html.contains("never"), "{html}");
        }
        server.stop(&world).await;
    });
}

#[test]
fn a_click_leads_to_a_conversion_with_its_values() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let mut tracked = campaign.into_active_model();
        tracked.click_window = Set(3600);
        let campaign = tracked.update(&world.db).await.unwrap();
        let banner = world.html_banner(&campaign, "x").await;
        let zone = world.zone(&agency).await;
        world.link(&banner, &zone).await;
        let tracker = tracker::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Sale".into()),
            status: Set(ConversionStatus::Approved),
            kind: Set(TrackerKind::Sale),
            variable_method: Set(VariableMethod::Default),
            ..Default::default()
        };
        let tracker = tracker.insert(&world.db).await.unwrap();
        let variable = tracker_variable::ActiveModel {
            tracker_id: Set(tracker.id),
            name: Set("basket".into()),
            data_type: Set(VariableType::Numeric),
            ..Default::default()
        };
        variable.insert(&world.db).await.unwrap();
        let link = campaign_tracker::ActiveModel {
            campaign_id: Set(campaign.id),
            tracker_id: Set(tracker.id),
            status: Set(ConversionStatus::Pending),
        };
        campaign_tracker::Entity::insert(link).exec_without_returning(&world.db).await.unwrap();

        let server = world.serve().await;
        let client = browser();
        let buy = format!("/d/conversion?trackerid={}&basket=EUR%2012.50", tracker.id);
        server.get(&client, &buy).await;
        let shown = ads(&server, &client, &zone.id.to_string()).await;
        let html = shown["reoxide-0-0"]["html"].as_str().unwrap();
        client.get(address(html, &format!("{}/d/click", server.url))).send().await.unwrap();
        // Landing pages can report a conversion within the second of the click.
        let agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
                     Chrome/120.0.0.0 Safari/537.36";
        let known = client.get(format!("{}{buy}", server.url));
        let known = known.header("user-agent", agent).header("accept-language", "sv-SE,sv;q=0.9");
        known.send().await.unwrap();
        // Nobody clicks in the future, whatever their cookies say.
        let later = format!("reoxide_rk=k{}_9999999999_{}", banner.id, zone.id);
        let forged = browser().get(format!("{}{buy}", server.url)).header("cookie", later);
        assert!(forged.send().await.unwrap().status().is_success());
        // Nor in a zone that does not exist. The click itself may be real.
        let now = chrono::Utc::now().timestamp();
        let cookie = format!("reoxide_rk=k{}_{now}_987656", banner.id);
        let strange = browser().get(format!("{}{buy}", server.url)).header("cookie", cookie);
        assert!(strange.send().await.unwrap().status().is_success());

        let script = format!("/d/conversion.js?trackerid={}", tracker.id);
        let script = server.get(&client, &script).await.text().await.unwrap();
        let report = script.split('"').find(|part| part.contains("/d/values")).unwrap();
        let report = report.replace("\\u0026", "&");
        client.get(format!("{report}&basket=7")).send().await.unwrap();

        server.stop(&world).await;
        let stored = conversion::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(stored.len(), 3, "there was no click before the first attempt");
        for conversion in &stored {
            assert_eq!(conversion.action, ConversionAction::Click);
            assert_eq!(conversion.status, ConversionStatus::Pending);
            assert_eq!(conversion.banner_id, banner.id);
        }
        let about: Vec<_> = stored
            .iter()
            .filter(|row| !row.browser.is_empty())
            .map(|row| [&row.browser, &row.os, &row.language].map(String::as_str))
            .collect();
        assert_eq!(about, [["Chrome 120.0.0.0", "Windows 10", "sv-SE"]]);
        let mut zones: Vec<_> = stored.iter().map(|conversion| conversion.zone_id).collect();
        zones.sort_unstable();
        assert_eq!(zones, [0, zone.id, zone.id]);
        let values = conversion_value::Entity::find().all(&world.db).await.unwrap();
        let mut values: Vec<_> = values.iter().map(|value| value.value.as_str()).collect();
        values.sort_unstable();
        assert_eq!(values, ["12.50", "12.50", "7"]);
    });
}

#[test]
fn answers_fit_the_tag_that_asks() {
    run(async |world| {
        let Scene { zone, .. } = scene(&world).await;
        let server = world.serve().await;
        let client = browser();

        let script = server.get(&client, &format!("/d/ad.js?zoneid={}", zone.id)).await;
        assert!(script.headers()["content-type"].to_str().unwrap().starts_with("text/javascript"));
        let script = script.text().await.unwrap();
        assert!(script.starts_with("document.write(\""), "{script}");

        let frame = server.get(&client, &format!("/d/frame?zoneid={}", zone.id)).await;
        assert!(
            frame.headers()["content-security-policy"].to_str().unwrap().starts_with("sandbox")
        );
        assert!(frame.text().await.unwrap().contains("<b>Sale</b>"));

        let request = client.get(format!("{}/d/async.json?zones={}", server.url, zone.id));
        let response = request.header("Origin", "https://site.example").send().await.unwrap();
        assert_eq!(response.headers()["access-control-allow-origin"], "https://site.example");
        assert_eq!(response.headers()["cache-control"], "private, no-store");

        let bad = server.get(&client, "/d/async.json?zones=1&prefix=%3Cscript%3E").await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        server.stop(&world).await;
    });
}
