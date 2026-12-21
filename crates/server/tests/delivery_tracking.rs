//! Views, clicks and conversions that count, and those that do not.

mod common;

use std::collections::BTreeMap;

use common::{Agency, Server, World, browser, eventually, run};
use reoxide_entity::enums::*;
use reoxide_entity::{
    ad_stat, banner, campaign, campaign_tracker, conversion, conversion_value, tracker,
    tracker_variable, video_stat, zone,
};
use reoxide_server::settings::Settings;
use reqwest::header::{COOKIE, LOCATION};
use reqwest::{Client, Method, StatusCode};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel};
use serde_json::{Value, json};

/// Reads the address after a marker, up to the closing quote, the way a browser would.
fn address(html: &str, marker: &str) -> String {
    let start = html.find(marker).unwrap_or_else(|| panic!("no {marker} in {html}"));
    let url = html[start..].split(['\'', '"']).next().unwrap();
    html_escape::decode_html_entities(url).into_owned()
}

/// The content of the first element whose start tag begins like this.
fn element(document: &str, tag: &str) -> String {
    let start = document.find(tag).unwrap_or_else(|| panic!("no {tag} in {document}"));
    let content = document[start..].split_once('>').unwrap().1;
    let name = tag.trim_start_matches('<').split(' ').next().unwrap();
    let content = content.split_once(&format!("</{name}>")).unwrap().0;
    content.replace("<![CDATA[", "").replace("]]>", "")
}

/// The ad of a zone, as asynchronous tags get it.
async fn shown(server: &Server, client: &Client, zone: &zone::Model) -> String {
    let path = format!("/d/async.json?zones={}&prefix=reoxide-0-", zone.id);
    let ads: Value = server.get(client, &path).await.json().await.unwrap();
    ads["reoxide-0-0"]["html"].as_str().unwrap().to_owned()
}

async fn text(server: &Server, client: &Client, path: &str) -> String {
    server.get(client, path).await.text().await.unwrap()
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

async fn settings(world: &World, change: impl FnOnce(&mut Settings)) {
    let mut settings = Settings::default();
    change(&mut settings);
    settings.save(&world.db).await.unwrap();
}

/// A crawler that the settings may ignore. Like `browser`, it does not follow redirects.
fn bot() -> Client {
    let no_redirects = reqwest::redirect::Policy::none();
    Client::builder().user_agent("ExampleBot/1.0").redirect(no_redirects).build().unwrap()
}

fn ignore_bots(settings: &mut Settings) {
    settings.logging.ignore_user_agents = vec!["examplebot".into()];
}

struct Scene {
    agency: Agency,
    campaign: campaign::Model,
    banner: banner::Model,
    zone: zone::Model,
}

/// An ad in a zone, from a campaign with windows for conversions.
async fn scene(world: &World, view_window: i32, click_window: i32) -> Scene {
    let agency = world.agency().await;
    let mut row = world.campaign(&agency, 0).await.into_active_model();
    row.view_window = Set(view_window);
    row.click_window = Set(click_window);
    let campaign = row.update(&world.db).await.unwrap();
    let banner = world.html_banner(&campaign, "<b>Sale</b>").await;
    let zone = world.zone(&agency).await;
    world.link(&banner, &zone).await;
    Scene { agency, campaign, banner, zone }
}

/// A tracker with one variable, linked to the campaigns.
async fn tracker(
    world: &World,
    agency: &Agency,
    method: VariableMethod,
    variable: (&str, &str),
    campaigns: &[&campaign::Model],
) -> tracker::Model {
    let row = tracker::ActiveModel {
        advertiser_id: Set(agency.advertiser.id),
        name: Set("Sale".into()),
        status: Set(ConversionStatus::Approved),
        kind: Set(TrackerKind::Sale),
        variable_method: Set(method),
        ..Default::default()
    };
    let tracker = row.insert(&world.db).await.unwrap();
    let (name, code) = variable;
    let row = tracker_variable::ActiveModel {
        tracker_id: Set(tracker.id),
        name: Set(name.into()),
        data_type: Set(VariableType::Numeric),
        code: Set(code.into()),
        ..Default::default()
    };
    row.insert(&world.db).await.unwrap();
    for campaign in campaigns {
        let link = campaign_tracker::ActiveModel {
            campaign_id: Set(campaign.id),
            tracker_id: Set(tracker.id),
            status: Set(ConversionStatus::Pending),
        };
        campaign_tracker::Entity::insert(link).exec_without_returning(&world.db).await.unwrap();
    }
    tracker
}

async fn conversions(world: &World) -> Vec<conversion::Model> {
    let mut rows = conversion::Entity::find().all(&world.db).await.unwrap();
    rows.sort_unstable_by_key(|row| row.id);
    rows
}

async fn values(world: &World) -> Vec<String> {
    let rows = conversion_value::Entity::find().all(&world.db).await.unwrap();
    let mut values: Vec<_> = rows.into_iter().map(|row| row.value).collect();
    values.sort_unstable();
    values
}

#[test]
fn previews_bots_and_unknown_events_are_not_counted() {
    run(async |world| {
        let agency = world.agency().await;
        let campaign = world.campaign(&agency, 0).await;
        let mut row = world.html_banner(&campaign, "").await.into_active_model();
        row.kind = Set(BannerKind::VideoInline);
        row.video = Set(Some(json!({ "file_url": "https://cdn.example/ad.mp4" })));
        let banner = row.update(&world.db).await.unwrap();
        let mut row = world.zone(&agency).await.into_active_model();
        row.kind = Set(ZoneKind::VideoInline);
        let zone = row.update(&world.db).await.unwrap();
        world.link(&banner, &zone).await;
        settings(&world, ignore_bots).await;
        let server = world.serve().await;
        let client = browser();

        let document = text(&server, &client, &format!("/d/vast?zoneid={}", zone.id)).await;
        let view = element(&document, "<Impression id=\"primary\"");
        let start = element(&document, "<Tracking event=\"start\"");
        for url in [&view, &start] {
            // Browsers and proxies may look whether an address exists before they load it.
            assert_eq!(client.head(url).send().await.unwrap().status(), StatusCode::OK);
            bot().get(url).send().await.unwrap();
        }
        client.get(start.replace("e=start", "e=nonsense")).send().await.unwrap();
        for url in [&view, &start] {
            client.get(url).send().await.unwrap();
        }
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, zone.id, 1, 0)]);
        let events = video_stat::Entity::find().all(&world.db).await.unwrap();
        let events: Vec<_> = events.iter().map(|row| (row.event.as_str(), row.count)).collect();
        assert_eq!(events, [("start", 1)]);
    });
}

#[test]
fn ads_that_stopped_still_count_if_the_settings_say_so() {
    run(async |world| {
        let Scene { campaign, banner, zone, .. } = scene(&world, 0, 0).await;
        settings(&world, |settings| settings.logging.block_inactive = false).await;
        let server = world.serve().await;
        let client = browser();
        let html = shown(&server, &client, &zone).await;

        let mut paused = campaign.into_active_model();
        paused.status = Set(CampaignStatus::Paused);
        paused.update(&world.db).await.unwrap();
        let _: i64 = redis::AsyncCommands::incr(&mut world.redis.clone(), "{reoxide}:version", 1)
            .await
            .unwrap();
        eventually(async || (!shown(&server, &client, &zone).await.contains("Sale")).then_some(()))
            .await;
        let view = address(&html, &format!("{}/d/view", server.url));
        client.get(view).send().await.unwrap();
        let click = client.get(address(&html, &format!("{}/d/click", server.url)));
        let response = click.send().await.unwrap();
        assert_eq!(response.headers()[LOCATION], "https://shop.example/landing");
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, zone.id, 1, 1)]);
    });
}

#[test]
fn clicks_in_emails_need_no_signature() {
    run(async |world| {
        let Scene { agency, banner, zone, .. } = scene(&world, 0, 0).await;
        let mut row = world.zone(&agency).await.into_active_model();
        row.kind = Set(ZoneKind::Email);
        let email = row.update(&world.db).await.unwrap();
        world.link(&banner, &email).await;
        settings(&world, |settings| settings.delivery.click_url_validity = 60).await;
        let server = world.serve().await;
        let click = async |zone: i64| {
            let path = format!("/d/click?zoneid={zone}&bannerid={}", banner.id);
            server.get(&browser(), &path).await
        };
        let response = click(email.id).await;
        assert_eq!(response.headers()[LOCATION], "https://shop.example/landing");
        assert_eq!(click(zone.id).await.status(), StatusCode::FORBIDDEN);
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, email.id, 0, 1)]);
    });
}

#[test]
fn clicks_without_a_signature_only_count_for_zones_that_have_the_ad() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world, 0, 0).await;
        // A zone of another manager, which never had the ad.
        let foreign = world.zone(&world.agency().await).await;
        let server = world.serve().await;
        let forged = format!("/d/click?b={}&z={}&t=1&s=made-up&trackonly=1", banner.id, foreign.id);
        let response = server.get(&browser(), &forged).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "signed parameters need a signature");
        // Revive's parameters need none, as links in emails and image tags cannot carry one.
        for zone_id in [foreign.id, zone.id] {
            let path = format!("/d/click?bannerid={}&zoneid={zone_id}&trackonly=1", banner.id);
            assert_eq!(server.get(&browser(), &path).await.status(), StatusCode::NO_CONTENT);
        }
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, 0, 0, 1), (banner.id, zone.id, 0, 1)]);
    });
}

#[test]
fn a_viewer_who_clicks_again_is_counted_once_per_period() {
    run(async |world| {
        let Scene { banner, zone, .. } = scene(&world, 0, 0).await;
        settings(&world, |settings| {
            settings.logging.click_block_seconds = 60;
            ignore_bots(settings);
        })
        .await;
        let server = world.serve().await;
        let client = browser();
        let html = shown(&server, &client, &zone).await;
        let click = address(&html, &format!("{}/d/click", server.url));
        let not_logged = format!("{click}&log=no");
        for (client, method, url) in [
            (&client, Method::GET, &click),
            (&client, Method::GET, &click),
            (&browser(), Method::GET, &not_logged),
            (&browser(), Method::HEAD, &click),
            (&bot(), Method::GET, &click),
            (&browser(), Method::GET, &click),
        ] {
            let response = client.request(method, url).send().await.unwrap();
            assert_eq!(response.headers()[LOCATION], "https://shop.example/landing", "{url}");
        }
        server.stop(&world).await;
        assert_eq!(totals(&world).await, [(banner.id, zone.id, 0, 2)]);
    });
}

#[test]
fn phone_numbers_take_nothing_from_the_page() {
    run(async |world| {
        let Scene { banner, .. } = scene(&world, 0, 0).await;
        let mut row = banner.clone().into_active_model();
        row.click_url = Set("tel:+4612345678".into());
        row.update(&world.db).await.unwrap();
        let server = world.serve().await;
        let path = format!("/d/click?bannerid={}&topic=shoes", banner.id);
        let response = server.get(&browser(), &path).await;
        assert_eq!(response.headers()[LOCATION], "tel:+4612345678");
        server.stop(&world).await;
    });
}

#[test]
fn a_view_leads_to_a_conversion_from_the_whole_address() {
    run(async |world| {
        let Scene { agency, campaign, banner, zone } = scene(&world, 3600, 0).await;
        let tracker =
            tracker(&world, &agency, VariableMethod::Default, ("basket", ""), &[&campaign]).await;
        settings(&world, |settings| settings.logging.anonymise_ip = false).await;
        let server = world.serve().await;
        let client = browser();
        let html = shown(&server, &client, &zone).await;
        client.get(address(&html, &format!("{}/d/view", server.url))).send().await.unwrap();
        // Values that are missing or that a page could not fill in are left out.
        for query in ["", "&basket=undefined"] {
            let path = format!("/d/conversion?trackerid={}{query}", tracker.id);
            server.get(&client, &path).await;
        }
        server.stop(&world).await;
        let found: Vec<_> = conversions(&world)
            .await
            .into_iter()
            .map(|row| (row.action, row.banner_id, row.zone_id, row.ip, row.window_seconds))
            .collect();
        let expected = (ConversionAction::View, banner.id, zone.id, "127.0.0.1".into(), 3600);
        assert_eq!(found, [expected.clone(), expected]);
        assert_eq!(values(&world).await, Vec::<String>::new());
    });
}

#[test]
fn only_clicks_within_their_window_lead_to_a_conversion() {
    run(async |world| {
        let Scene { agency, campaign: closed, banner: late, .. } = scene(&world, 0, 0).await;
        let mut row = world.campaign(&agency, 0).await.into_active_model();
        row.click_window = Set(60);
        let open = row.update(&world.db).await.unwrap();
        let banner = world.html_banner(&open, "<b>Open</b>").await;
        let campaigns = [&closed, &open];
        let tracker =
            tracker(&world, &agency, VariableMethod::Default, ("basket", ""), &campaigns).await;
        settings(&world, ignore_bots).await;
        let server = world.serve().await;
        let now = chrono::Utc::now().timestamp();
        let convert = async |client: Client, method: Method, ad: i64, ago: i64| {
            let url = format!("{}/d/conversion?trackerid={}", server.url, tracker.id);
            let cookie = format!("reoxide_rk=k{ad}_{}_0", now - ago);
            client.request(method, url).header(COOKIE, cookie).send().await.unwrap();
        };
        // A campaign without a window for clicks has no conversions after them.
        convert(browser(), Method::GET, late.id, 0).await;
        convert(browser(), Method::GET, banner.id, 3600).await;
        convert(bot(), Method::GET, banner.id, 0).await;
        convert(browser(), Method::HEAD, banner.id, 0).await;
        convert(browser(), Method::GET, banner.id, 30).await;
        server.stop(&world).await;
        let found: Vec<_> =
            conversions(&world).await.into_iter().map(|row| (row.action, row.banner_id)).collect();
        assert_eq!(found, [(ConversionAction::Click, banner.id)]);
    });
}

#[test]
fn conversion_scripts_read_values_the_way_the_tracker_says() {
    run(async |world| {
        let Scene { agency, campaign, zone, .. } = scene(&world, 0, 3600).await;
        let method = VariableMethod::Dom;
        let dom = tracker(&world, &agency, method, ("basket", ""), &[&campaign]).await;
        let method = VariableMethod::Custom;
        let code = ("order", "return document.title;");
        let custom = tracker(&world, &agency, method, code, &[]).await;
        let server = world.serve().await;
        let client = browser();
        let script = async |query: String| {
            text(&server, &client, &format!("/d/conversion.js?{query}")).await
        };
        assert_eq!(script("trackerid=987654".into()).await, "");
        assert_eq!(script(format!("trackerid={}", dom.id)).await, "", "nothing was clicked");
        let found = script(format!("trackerid={}&append=1", custom.id)).await;
        let readers = "(null,[[\"order\",0,function(){return document.title;\n}],],\"\");";
        assert!(found.ends_with(readers), "{found}");

        let html = shown(&server, &client, &zone).await;
        client.get(address(&html, &format!("{}/d/click", server.url))).send().await.unwrap();
        let found = script(format!("trackerid={}", dom.id)).await;
        assert!(found.contains(",[[\"basket\",1],],\"\");"), "{found}");
        let report = found.split('"').find(|part| part.contains("/d/values")).unwrap();
        let report = report.replace("\\u0026", "&");
        client.head(format!("{report}&basket=5")).send().await.unwrap();
        client.get(&report).send().await.unwrap();
        client.get(format!("{report}&basket=7")).send().await.unwrap();
        server.stop(&world).await;
        assert_eq!(conversions(&world).await.len(), 1);
        assert_eq!(values(&world).await, ["7"]);
    });
}

#[test]
fn nothing_is_counted_that_the_settings_turn_off() {
    run(async |world| {
        let Scene { agency, campaign, banner, zone } = scene(&world, 0, 3600).await;
        let tracker =
            tracker(&world, &agency, VariableMethod::Default, ("basket", ""), &[&campaign]).await;
        let server = world.serve().await;
        let html = shown(&server, &browser(), &zone).await;
        let before = server.url.clone();
        server.stop(&world).await;

        settings(&world, |settings| {
            settings.logging.impressions = false;
            settings.logging.clicks = false;
            settings.logging.conversions = false;
        })
        .await;
        // The page was shown before the change.
        let server = world.serve().await;
        let html = html.replace(&before, &server.url);
        let client = browser();
        client.get(address(&html, &format!("{}/d/view", server.url))).send().await.unwrap();
        let click = client.get(address(&html, &format!("{}/d/click", server.url)));
        let response = click.send().await.unwrap();
        assert_eq!(response.headers()[LOCATION], "https://shop.example/landing");
        let now = chrono::Utc::now().timestamp();
        let cookie = format!("reoxide_rk=k{}_{now}_{}", banner.id, zone.id);
        let path = format!("{}/d/conversion?trackerid={}", server.url, tracker.id);
        client.get(path).header(COOKIE, cookie).send().await.unwrap();
        server.stop(&world).await;
        assert_eq!(totals(&world).await, []);
        assert_eq!(conversions(&world).await.len(), 0);
    });
}
