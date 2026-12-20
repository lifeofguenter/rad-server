//! Statistics, conversions, preferences, settings, logs, the search and tags.

mod common;

use chrono::{DateTime, Duration, Timelike, Utc};
use common::{Agency, Client, Server, World, browser, eventually, run};
use reoxide_entity::enums::{
    AccountKind, ConversionAction, ConversionStatus, Permission, TrackerKind, VariableMethod,
    VariablePurpose, VariableType, ZoneKind,
};
use reoxide_entity::{
    ad_stat, banner, campaign, conversion, conversion_value, setting, tracker, tracker_variable,
    video_stat, zone,
};
use rust_decimal::Decimal;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel, QueryOrder};
use serde_json::{Value, json};
use uuid::Uuid;

struct Office {
    agency: Agency,
    server: Server,
    client: Client,
    campaign: campaign::Model,
    banner: banner::Model,
    zone: zone::Model,
}

async fn office(world: &World) -> Office {
    let agency = world.agency().await;
    world.user(agency.manager.account_id, "anna", &[Permission::ManagerDelete]).await;
    let campaign = world.campaign(&agency, 0).await;
    let banner = world.html_banner(&campaign, "<b>Buy!</b>").await;
    let zone = world.zone(&agency).await;
    world.link(&banner, &zone).await;
    let server = world.serve().await;
    let client = Client::login(&server, "anna").await;
    Office { agency, server, client, campaign, banner, zone }
}

fn at(time: &str) -> DateTime<Utc> {
    format!("{time}Z").parse().unwrap()
}

async fn stat(world: &World, time: &str, ids: (i64, i64), counts: (i64, i64), revenue: i64) {
    let row = ad_stat::ActiveModel {
        interval_start: Set(at(time)),
        campaign_id: Set(world.campaign_of(ids.0).await),
        banner_id: Set(ids.0),
        zone_id: Set(ids.1),
        impressions: Set(counts.0),
        clicks: Set(counts.1),
        revenue: Set(Decimal::from(revenue)),
        priced: Set(true),
        ..Default::default()
    };
    ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
}

fn rows(statistics: &Value) -> Vec<(String, i64, i64)> {
    let rows = statistics["rows"].as_array().unwrap().iter();
    rows.map(|row| {
        let number = |name: &str| row[name].as_i64().unwrap();
        (row["name"].as_str().unwrap().to_owned(), number("impressions"), number("clicks"))
    })
    .filter(|(_, impressions, clicks)| impressions + clicks > 0)
    .collect()
}

#[test]
fn statistics_follow_the_accounts_days() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let ids = (office.banner.id, office.zone.id);
        stat(&world, "2026-01-31T22:30:00", ids, (1000, 10), 5).await;
        // Already February in Stockholm.
        stat(&world, "2026-01-31T23:00:00", ids, (500, 1), 1).await;
        // A request without an ad, and one without a zone.
        stat(&world, "2026-01-31T23:00:00", (0, office.zone.id), (77, 0), 0).await;
        stat(&world, "2026-02-01T10:00:00", (office.banner.id, 0), (20, 0), 0).await;
        let period = "from=2026-01-30&to=2026-02-02";

        let days = client.get(&format!("/statistics?by=day&{period}")).await.ok();
        assert_eq!(
            rows(&days),
            [("2026-01-31".to_owned(), 1500, 11), ("2026-02-01".to_owned(), 20, 0),]
        );
        assert_eq!(days["rows"].as_array().unwrap().len(), 4, "days without events are shown");
        let zone = json!({ "timezone": "Europe/Stockholm" });
        client.put("/preferences", zone).await.ok();
        let days = client.get(&format!("/statistics?by=day&{period}")).await.ok();
        assert_eq!(
            rows(&days),
            [("2026-01-31".to_owned(), 1000, 10), ("2026-02-01".to_owned(), 520, 1),]
        );
        assert_eq!(days["total"]["impressions"], 1520);
        assert_eq!(days["total"]["revenue"], 6.0);
        assert_eq!(days["rows"][1]["ecpm"], 5.0);
        let months = client.get("/statistics?by=month&to=2026-02-02").await.ok();
        assert_eq!(months["from"], "2026-01-31", "it begins with the first event");
        assert_eq!(rows(&months).len(), 2);
        let hours = client.get("/statistics?by=hour&from=2026-02-01&to=2026-02-01").await.ok();
        assert_eq!(rows(&hours)[0].0, "00:00 - 00:59");

        let zones = client.get(&format!("/statistics?by=zone&{period}")).await.ok();
        let names: Vec<_> = rows(&zones).into_iter().map(|row| (row.0, row.1)).collect();
        let expected = [(office.zone.name.clone(), 1500), ("Direct selection".into(), 20)];
        assert_eq!(names, expected);
        let path = format!("/statistics?by=banner&campaign={}&{period}", office.campaign.id);
        let banners = client.get(&path).await.ok();
        assert_eq!(banners["path"][0]["name"], office.campaign.name);
        assert_eq!(rows(&banners), [(office.banner.name.clone(), 1520, 11)]);
        client.get("/statistics?by=day&campaign=999999").await.fails(404);
        client.get("/statistics?by=manager").await.fails(403);

        // What was shown in a zone stays there when the zone is gone.
        let second = world.zone(&office.agency).await;
        let time = "2026-02-01T10:00:00";
        stat(&world, time, (office.banner.id, second.id), (30, 3), 0).await;
        client.delete(&format!("/zones/{}", second.id)).await.ok();
        let zones = client.get(&format!("/statistics?by=zone&{period}")).await.ok();
        let names: Vec<_> = rows(&zones).into_iter().map(|row| (row.0, row.1)).collect();
        let expected = [
            (office.zone.name.clone(), 1500),
            ("Direct selection".into(), 20),
            ("Deleted zones".into(), 30),
        ];
        assert_eq!(names, expected);
        let websites = client.get(&format!("/statistics?by=website&{period}")).await.ok();
        assert_eq!(rows(&websites)[2].0, "Deleted websites");

        // Everything can be exported.
        let url = format!("{}/api/statistics/export?by=day&{period}", office.server.url);
        let file = client.http.get(url).send().await.unwrap();
        assert!(file.headers()["content-disposition"].to_str().unwrap().contains(".xlsx"));
        assert!(file.bytes().await.unwrap().starts_with(b"PK"));
        office.server.stop(&world).await;
    });
}

#[test]
fn accounts_only_see_their_own_statistics() {
    run(async |world: World| {
        let office = office(&world).await;
        let other = world.agency().await;
        let theirs = world.campaign(&other, 0).await;
        let their_banner = world.html_banner(&theirs, "x").await;
        let their_zone = world.zone(&other).await;
        let ids = (office.banner.id, office.zone.id);
        stat(&world, "2026-02-01T10:00:00", ids, (100, 1), 0).await;
        stat(&world, "2026-02-01T10:00:00", (their_banner.id, their_zone.id), (7, 0), 0).await;
        world.user(office.agency.advertiser.account_id, "buyer", &[]).await;
        world.user(office.agency.website.account_id, "site", &[]).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let period = "from=2026-02-01&to=2026-02-01";

        let root = Client::login(&office.server, "root").await;
        let managers = root.get(&format!("/statistics?by=manager&{period}")).await.ok();
        assert_eq!(rows(&managers).len(), 2);
        assert_eq!(managers["total"]["impressions"], 107);
        let one = format!("/statistics?by=day&manager={}&{period}", other.manager.id);
        assert_eq!(root.get(&one).await.ok()["total"]["impressions"], 7);
        root.get("/statistics?by=campaign").await.fails(403);

        let total = async |client: &Client, query: &str| {
            let answer = client.get(&format!("/statistics?{query}&{period}")).await;
            answer.ok()["total"]["impressions"].as_i64().unwrap()
        };
        assert_eq!(total(&office.client, "by=day").await, 100);
        let buyer = Client::login(&office.server, "buyer").await;
        let site = Client::login(&office.server, "site").await;
        assert_eq!(total(&buyer, "by=campaign").await, 100);
        assert_eq!(total(&site, "by=zone").await, 100);
        for query in [
            format!("by=day&zone={}", their_zone.id),
            format!("by=day&campaign={}", theirs.id),
            format!("by=day&banner={}", their_banner.id),
        ] {
            for client in [&office.client, &buyer, &site] {
                client.get(&format!("/statistics?{query}")).await.fails(404);
            }
        }

        // Names of anonymous campaigns and of the websites they ran on stay secret.
        let name = office.zone.name.clone();
        let zones = buyer.get(&format!("/statistics?by=zone&{period}")).await.ok();
        assert_eq!(rows(&zones)[0].0, name);
        let mut row = office.campaign.clone().into_active_model();
        row.anonymous = Set(true);
        row.update(&world.db).await.unwrap();
        let zones = buyer.get(&format!("/statistics?by=zone&{period}")).await.ok();
        assert_eq!(rows(&zones)[0].0, format!("Hidden zone {}", office.zone.id));
        let campaigns = site.get(&format!("/statistics?by=campaign&{period}")).await.ok();
        assert_eq!(rows(&campaigns)[0].0, format!("Hidden campaign {}", office.campaign.id));
        let path = format!("/statistics?by=day&campaign={}&{period}", office.campaign.id);
        let path = site.get(&path).await.ok()["path"].to_string();
        assert!(!path.contains(&office.campaign.name), "{path}");
        let own = office.client.get(&format!("/statistics?by=campaign&{period}")).await.ok();
        assert_eq!(rows(&own)[0].0, office.campaign.name);
        office.server.stop(&world).await;
    });
}

struct Shop {
    tracker: tracker::Model,
    value: tracker_variable::Model,
}

async fn shop(world: &World, office: &Office) -> Shop {
    let tracker = tracker::ActiveModel {
        advertiser_id: Set(office.agency.advertiser.id),
        name: Set("Shop".into()),
        status: Set(ConversionStatus::Approved),
        kind: Set(TrackerKind::Sale),
        variable_method: Set(VariableMethod::Js),
        ..Default::default()
    };
    let tracker = tracker.insert(&world.db).await.unwrap();
    let value = tracker_variable::ActiveModel {
        tracker_id: Set(tracker.id),
        name: Set("total".into()),
        data_type: Set(VariableType::Numeric),
        purpose: Set(Some(VariablePurpose::BasketValue)),
        hidden: Set(true),
        ..Default::default()
    };
    Shop { tracker, value: value.insert(&world.db).await.unwrap() }
}

impl Shop {
    async fn convert(
        &self,
        world: &World,
        office: &Office,
        time: &str,
        status: ConversionStatus,
        processed: bool,
    ) -> i64 {
        let row = conversion::ActiveModel {
            key: Set(Uuid::now_v7()),
            tracker_id: Set(self.tracker.id),
            campaign_id: Set(office.campaign.id),
            banner_id: Set(office.banner.id),
            zone_id: Set(office.zone.id),
            converted_at: Set(at(time)),
            action_at: Set(at(time)),
            action: Set(ConversionAction::Click),
            window_seconds: Set(86400),
            status: Set(status),
            processed: Set(processed),
            ..Default::default()
        };
        let id = row.insert(&world.db).await.unwrap().id;
        let value = conversion_value::ActiveModel {
            conversion_id: Set(id),
            variable_id: Set(self.value.id),
            value: Set("12.50".into()),
        };
        value.insert(&world.db).await.unwrap();
        id
    }
}

#[test]
fn judging_a_conversion_changes_the_statistics_once() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let office = office(&world).await;
        let client = &office.client;
        let shop = shop(&world, &office).await;
        let time = "2026-02-01T10:20:00";
        let id = shop.convert(&world, &office, time, ConversionStatus::Pending, true).await;
        let new = shop.convert(&world, &office, time, ConversionStatus::Pending, false).await;
        let figures = async || {
            let path = "/statistics?by=day&from=2026-02-01&to=2026-02-01";
            let total = client.get(path).await.ok()["total"].clone();
            let number = |name: &str| total[name].as_f64().unwrap();
            (number("conversions"), number("pending_conversions"), number("basket_value"))
        };
        assert_eq!(figures().await, (0.0, 2.0, 0.0));
        let judge = async |id: i64, status: &str| {
            let change = json!([{ "id": id, "status": status }]);
            client.put("/conversions/status", change).await.ok();
        };
        judge(id, "approved").await;
        judge(id, "approved").await;
        assert_eq!(figures().await, (1.0, 1.0, 12.5));
        // What was added is taken out again, even if the variable means something else by now.
        let mut changed = shop.value.clone().into_active_model();
        changed.purpose = Set(Some(VariablePurpose::NumItems));
        changed.update(&world.db).await.unwrap();
        judge(id, "duplicate").await;
        judge(id, "ignored").await;
        assert_eq!(figures().await, (0.0, 1.0, 0.0));
        // Maintenance has not seen this one yet and will count it itself.
        judge(new, "approved").await;
        assert_eq!(figures().await.0, 0.0);
        let row = conversion::Entity::find_by_id(new).one(&world.db).await.unwrap().unwrap();
        assert_eq!((row.status, row.counted), (ConversionStatus::Approved, false));

        // Somebody else may have made the list shorter since.
        let days = "from=2026-02-01&to=2026-02-01";
        let last = client.get(&format!("/conversions?{days}&per_page=1&page=99")).await.ok();
        assert_eq!(last["rows"].as_array().unwrap().len(), 1, "the last page instead");
        let log = client.get("/audit?per_page=1&page=99").await.ok();
        assert_eq!(log["rows"].as_array().unwrap().len(), 1, "here too");

        let list = client.get("/conversions?from=2026-02-01&to=2026-02-01&per_page=1").await.ok();
        assert_eq!((&list["total"], list["rows"].as_array().unwrap().len()), (&json!(2), 1));
        assert_eq!(list["rows"][0]["values"], json!([{ "name": "total", "value": "12.50" }]));
        let path = "/conversions?from=2026-02-01&to=2026-02-01&status=ignored";
        assert_eq!(client.get(path).await.ok()["rows"][0]["id"], id);
        let path = "/conversions?from=2026-02-01&to=2026-02-01&hour=9";
        assert_eq!(client.get(path).await.ok()["total"], 0);

        // Websites see conversions, but neither hidden values nor the buttons.
        world.user(office.agency.website.account_id, "site", &[]).await;
        let site = Client::login(&office.server, "site").await;
        let list = site.get("/conversions?from=2026-02-01&to=2026-02-01").await.ok();
        assert_eq!((&list["total"], &list["rows"][0]["values"]), (&json!(2), &json!([])));
        let change = json!([{ "id": id, "status": "approved" }]);
        site.put("/conversions/status", change.clone()).await.fails(403);
        let other = world.agency().await;
        world.user(other.manager.account_id, "other", &[]).await;
        let other = Client::login(&office.server, "other").await;
        other.put("/conversions/status", change).await.fails(404);
        assert_eq!(figures().await.0, 0.0);
        office.server.stop(&world).await;
    });
}

#[test]
fn reports_are_made_for_those_who_may_have_them() {
    run(async |world: World| {
        let office = office(&world).await;
        let shop = shop(&world, &office).await;
        let time = "2026-02-01T10:20:00";
        shop.convert(&world, &office, time, ConversionStatus::Approved, true).await;
        stat(&world, "2026-02-01T10:00:00", (office.banner.id, office.zone.id), (9, 1), 0).await;
        world.user(office.agency.website.account_id, "site", &[]).await;
        let site = Client::login(&office.server, "site").await;
        let period = "from=2026-02-01&to=2026-02-01";
        let campaign = office.campaign.id;
        let reports = [
            (format!("advertising-analysis?{period}&sheets=daily,campaign,zone"), true),
            (
                format!("campaign-analysis?{period}&campaign={campaign}&sheets=daily,banner,zone"),
                false,
            ),
            (format!("campaign-delivery?{period}"), false),
            (
                format!(
                    "conversion-tracking?{period}&sheets=performance,connections,variables,values,detail"
                ),
                true,
            ),
        ];
        for (report, for_websites) in &reports {
            let url = format!("{}/api/reports/{report}", office.server.url);
            let answer = office.client.http.get(&url).send().await.unwrap();
            assert_eq!(answer.status(), 200, "{report}");
            assert!(answer.bytes().await.unwrap().starts_with(b"PK"), "{report}");
            let answer = site.http.get(&url).send().await.unwrap();
            assert_eq!(answer.status(), if *for_websites { 200 } else { 403 }, "{report}");
        }
        office.client.get("/reports/advertising-analysis").await.fails(422);
        office.client.get("/reports/account-breakdown").await.fails(403);
        office.server.stop(&world).await;
    });
}

#[test]
fn preferences_are_inherited() {
    run(async |world: World| {
        let office = office(&world).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        world.user(office.agency.advertiser.account_id, "buyer", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let buyer = Client::login(&office.server, "buyer").await;
        let anna = &office.client;
        let decimals = async |client: &Client| {
            client.get("/preferences").await.ok()["values"]["percentage_decimals"].clone()
        };
        root.put("/preferences", json!({ "percentage_decimals": 4 })).await.ok();
        assert_eq!((decimals(anna).await, decimals(&buyer).await), (json!(4), json!(4)));
        anna.put("/preferences", json!({ "percentage_decimals": 1 })).await.ok();
        assert_eq!((decimals(anna).await, decimals(&buyer).await), (json!(1), json!(1)));
        // Going back to the inherited value follows it from then on.
        anna.put("/preferences", json!({ "percentage_decimals": 4 })).await.ok();
        root.put("/preferences", json!({ "percentage_decimals": 3 })).await.ok();
        assert_eq!(decimals(anna).await, json!(3));

        buyer.put("/preferences", json!({ "timezone": "Europe/Berlin" })).await.fails(403);
        anna.put("/preferences", json!({ "warn_email_admin": false })).await.fails(403);
        anna.put("/preferences", json!({ "timezone": "Mars/Base" })).await.fails(400);
        let problem = anna.put("/preferences", json!({ "week_start_day": 9 })).await.fails(422);
        assert!(problem["fields"]["week_start_day"].is_string());
        office.server.stop(&world).await;
    });
}

#[test]
fn settings_are_for_administrators() {
    run(async |world: World| {
        let office = office(&world).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        for path in ["/settings", "/events", "/maintenance"] {
            office.client.get(path).await.fails(403);
            root.get(path).await.ok();
        }
        let change = json!({ "logging": { "click_block_seconds": 30 } });
        office.client.put("/settings", change.clone()).await.fails(403);
        root.put("/settings", change).await.ok();
        let change = json!({ "interface": { "application_name": "Adverts" } });
        let saved = root.put("/settings", change).await.ok();
        assert_eq!(saved["settings"]["logging"]["click_block_seconds"], 30, "other groups stay");
        // Somebody else may be changing another group at the same time.
        let stored = setting::Entity::find().order_by_asc(setting::Column::Name);
        let stored = stored.all(&world.db).await.unwrap();
        let groups: Vec<_> = stored.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(groups, ["interface", "logging"]);
        root.put("/settings", json!({ "logging": { "clikcs": true } })).await.fails(400);
        for wrong in [
            json!({ "interval_minutes": 7 }),
            // Nothing can be planned for an ad that is never clicked.
            json!({ "default_click_ratio": 0 }),
            json!({ "default_conversion_ratio": 0 }),
        ] {
            root.put("/settings", json!({ "priority": wrong })).await.fails(422);
        }
        let shown = office.client.get("/session").await.ok();
        assert_eq!(shown["features"]["name"], "Adverts");
        root.post("/maintenance/priorities", json!({})).await.ok();
        office.server.stop(&world).await;
    });
}

#[test]
fn the_audit_log_shows_everyone_their_part() {
    run(async |world: World| {
        let office = office(&world).await;
        let anna = &office.client;
        let path = format!("/campaigns/{}", office.campaign.id);
        let mut form = anna.get(&path).await.ok();
        form["name"] = json!("Renamed");
        form["comments"] = json!("do not tell");
        anna.put(&path, form).await.ok();
        let advertiser = office.agency.advertiser.account_id;
        world.user(advertiser, "buyer", &[Permission::UserLogAccess]).await;
        world.user(advertiser, "guest", &[]).await;
        let buyer = Client::login(&office.server, "buyer").await;
        let guest = Client::login(&office.server, "guest").await;

        let log = anna.get(&format!("/audit?campaign={}", office.campaign.id)).await.ok();
        let entry = &log["rows"][0];
        assert_eq!((&entry["action"], &entry["username"]), (&json!("update"), &json!("anna")));
        assert_eq!(entry["fields"]["name"]["to"], "Renamed");
        assert_eq!(entry["fields"]["comments"]["to"], "do not tell");
        let log = buyer.get("/audit").await.ok();
        assert_eq!(log["total"], 1);
        assert!(!log.to_string().contains("do not tell"), "{log}");
        // Nor do they see codes and rules anywhere else.
        let banner = format!("/banners/{}", office.banner.id);
        let code = json!({ "prepend": "<i>hidden code", "append": "" });
        anna.put(&format!("{banner}/advanced"), code).await.ok();
        let rule = json!({ "logical": "and", "type": "source", "op": "is", "value": "hidden" });
        let rules =
            json!({ "rules": [rule], "total_cap": 2, "session_cap": 0, "block_seconds": 0 });
        anna.put(&format!("{banner}/rules"), rules).await.ok();
        let log = buyer.get("/audit").await.ok();
        assert!(log.to_string().contains("total_cap"), "{log}");
        let tracker = json!({
            "advertiser_id": office.agency.advertiser.id, "name": "Shop", "description": "",
            "status": "approved", "kind": "sale", "view_window": 0, "click_window": 0,
            "link_campaigns": false,
        });
        let tracker = anna.post("/trackers", tracker).await.ok()["id"].clone();
        let codes = json!({ "codes": [{ "code": "<i>hidden tracker code", "paused": false }] });
        anna.put(&format!("/trackers/{tracker}/codes"), codes).await.ok();
        let variables = json!({
            "variable_method": "js",
            "variables": [{
                "id": null, "name": "margin", "description": "hidden margin", "data_type": "numeric",
                "purpose": null, "reject_if_empty": false, "is_unique": false, "unique_window": 0,
                "hidden": true, "code": "", "websites": [],
            }],
        });
        anna.put(&format!("/trackers/{tracker}/variables"), variables).await.ok();
        assert!(anna.get("/audit").await.ok().to_string().contains("hidden margin"));
        let log = buyer.get("/audit").await.ok();
        assert!(!log.to_string().contains("hidden"), "{log}");
        guest.get("/audit").await.fails(403);
        let other = world.agency().await;
        world.user(other.manager.account_id, "other", &[]).await;
        let other = Client::login(&office.server, "other").await;
        assert_eq!(other.get("/audit").await.ok()["total"], 0);
        other.get(&format!("/audit?campaign={}", office.campaign.id)).await.fails(404);

        let dashboard = anna.get("/dashboard").await.ok();
        assert_eq!(dashboard["days"].as_array().unwrap().len(), 7);
        assert_eq!(
            (&dashboard["has_campaigns"], &dashboard["changes"][0]["name"]),
            (&json!(true), &json!("Shop"))
        );
        assert_eq!(other.get("/dashboard").await.ok()["has_campaigns"], false);
        buyer.get("/dashboard").await.fails(403);
        office.server.stop(&world).await;
    });
}

#[test]
fn the_first_page_shows_today_and_the_six_days_before() {
    run(async |world: World| {
        let office = office(&world).await;
        let ids = (office.banner.id, office.zone.id);
        let now = Utc::now();
        let today = now.date_naive();
        let on = |days: i64, time: &str| format!("{}T{time}:00", today - Duration::days(days));
        for (time, counts) in [
            (on(0, "00:00"), (5, 1)),
            (on(6, "12:00"), (10, 2)),
            // A week ago, but later than it is now.
            (on(7, "23:00"), (400, 40)),
            (on(7, "00:00"), (20, 3)),
            (on(13, "12:00"), (30, 4)),
            (on(14, "23:00"), (1000, 100)),
        ] {
            stat(&world, &time, ids, counts, 0).await;
        }
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        for client in [&office.client, &root] {
            let shown = client.get("/dashboard").await.ok();
            let days = shown["days"].as_array().unwrap();
            assert_eq!(days.len(), 7);
            let day = |days: i64, impressions: i64, clicks: i64| {
                let day = today - Duration::days(days);
                json!({ "day": day, "impressions": impressions, "clicks": clicks })
            };
            assert_eq!((&days[0], &days[6]), (&day(6, 10, 2), &day(0, 5, 1)));
            // Half a day is not compared with a whole one.
            let is_last_hour = i64::from(now.hour() == 23);
            assert_eq!(shown["previous_impressions"], 50 + 400 * is_last_hour);
            assert_eq!(shown["previous_clicks"], 7 + 40 * is_last_hour);
        }
        office.server.stop(&world).await;
    });
}

#[test]
fn objects_are_found_and_opened() {
    run(async |world: World| {
        let office = office(&world).await;
        let other = world.agency().await;
        let theirs = world.campaign(&other, 0).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let search = async |client: &Client, query: &str| {
            let found = client.get(&format!("/search?query={query}")).await.ok();
            let found = found.as_array().unwrap().clone();
            found.iter().map(|row| (row["kind"].clone(), row["id"].clone())).collect::<Vec<_>>()
        };
        let own = (json!("campaign"), json!(office.campaign.id));
        let foreign = (json!("campaign"), json!(theirs.id));
        let found = search(&office.client, &office.campaign.name).await;
        assert!(found.contains(&own) && !found.contains(&foreign), "{found:?}");
        assert!(search(&office.client, &office.campaign.id.to_string()).await.contains(&own));
        assert!(search(&office.client, "%25").await.is_empty());

        let root = Client::login(&office.server, "root").await;
        assert!(search(&root, &theirs.name).await.contains(&foreign));
        root.get(&format!("/campaigns/{}", theirs.id)).await.fails(404);
        let open = json!({ "kind": "campaign", "id": theirs.id });
        let current = root.put("/session/object", open.clone()).await.ok();
        assert_eq!(current["account"]["id"], other.manager.account_id);
        root.get(&format!("/campaigns/{}", theirs.id)).await.ok();
        office.client.put("/session/object", open).await.fails(404);
        let set =
            json!({ "website_id": null, "name": "Nordic", "description": "", "comments": "" });
        let set = office.client.post("/rule-sets", set).await.ok()["id"].clone();
        let current = root.put("/session/object", json!({ "kind": "rule_set", "id": set })).await;
        assert_eq!(current.ok()["account"]["id"], office.agency.manager.account_id);
        root.get(&format!("/rule-sets/{set}")).await.ok();
        office.server.stop(&world).await;
    });
}

/// The addresses in the code of a tag.
fn addresses(code: &str) -> Vec<String> {
    let parts = code.split(['"', '\'']).filter(|part| part.starts_with("http"));
    parts.map(|part| html_escape::decode_html_entities(part).into_owned()).collect()
}

#[test]
fn tags_lead_to_ads() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let zone = office.zone.id;
        let viewer = browser();
        let tag =
            async |path: &str| client.get(path).await.ok()["code"].as_str().unwrap().to_owned();
        for kind in ["iframe", "popup", "layer", "javascript"] {
            let code = tag(&format!("/zones/{zone}/tags/{kind}?source=news&target=_top")).await;
            // Scripts escape characters in their own way.
            let code = code.replace("\\u0026", "&");
            let address = addresses(&code).into_iter().next().unwrap_or_else(|| panic!("{code}"));
            let response = viewer.get(&address).send().await.unwrap();
            assert_eq!(response.status(), 200, "{kind}: {address}");
            let content = response.text().await.unwrap();
            let shows = if kind == "popup" { "/d/popup?" } else { "Buy!" };
            assert!(content.contains(shows), "{kind}: {content}");
        }
        let shown = client.get(&format!("/zones/{zone}/tags/async")).await.ok();
        let [header, code] = ["header", "code"].map(|part| shown[part].as_str().unwrap());
        assert!(code.contains(&format!("data-reoxide-zoneid=\"{zone}\"")), "{code}");
        assert!(!code.contains("<script"), "a page needs it once, not for every zone: {code}");
        let script = viewer.get(&addresses(header)[0]).send().await.unwrap().text().await.unwrap();
        let id = code.split("data-reoxide-id=\"").nth(1).unwrap().split('"').next().unwrap();
        assert!(script.contains(id), "tag and script agree on the id");
        client.get(&format!("/zones/{zone}/tags/vast")).await.fails(409);

        let website = office.agency.website.id;
        let tags = client.get(&format!("/websites/{website}/tags/page")).await.ok();
        let header = addresses(tags["header"].as_str().unwrap());
        let script = viewer.get(&header[0]).send().await.unwrap().text().await.unwrap();
        assert!(script.contains("reoxideShow"));
        assert_eq!(tags["zones"][0]["code"], format!("<script>reoxideShow('{zone}');</script>"));

        client.get("/tags/javascript?what=468x60").await.fails(403);
        world.user(office.agency.website.account_id, "site", &[]).await;
        let site = Client::login(&office.server, "site").await;
        site.get(&format!("/zones/{zone}/tags/async")).await.fails(403);
        site.get(&format!("/websites/{website}/tags/async")).await.fails(403);

        let shop = shop(&world, &office).await;
        let code = tag(&format!("/trackers/{}/tags/javascript", shop.tracker.id)).await;
        assert!(code.contains("var total ="), "{code}");
        for address in addresses(&code) {
            let response = viewer.get(&address).send().await.unwrap();
            assert_eq!(response.status(), 200, "{address}");
        }

        // Other networks charge for what their codes report.
        let path = format!("/trackers/{}", shop.tracker.id);
        let codes = json!({ "codes": [{ "code": "<i>other network</i>", "paused": false }] });
        client.put(&format!("{path}/codes"), codes).await.ok();
        let script = async |options: &str| {
            let code = tag(&format!("{path}/tags/javascript{options}")).await;
            let mut addresses = addresses(&code).into_iter();
            let address = addresses.find(|address| address.contains("/conversion.js")).unwrap();
            viewer.get(&address).send().await.unwrap().text().await.unwrap()
        };
        let is_shown = async || script("?append=1").await.contains("other network");
        eventually(async || is_shown().await.then_some(())).await;
        assert_eq!(script("").await, "", "there are no codes without a conversion");
        office.server.stop(&world).await;
    });
}

#[test]
fn video_statistics_show_how_far_people_watched() {
    run(async |world: World| {
        let office = office(&world).await;
        for (event, count) in [("start", 10), ("complete", 4)] {
            let row = video_stat::ActiveModel {
                interval_start: Set(at("2026-02-01T10:00:00")),
                campaign_id: Set(office.campaign.id),
                banner_id: Set(office.banner.id),
                zone_id: Set(office.zone.id),
                event: Set(event.into()),
                count: Set(count),
            };
            video_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
        }
        assert_eq!(office.zone.kind, ZoneKind::Banner);
        let period = "from=2026-02-01&to=2026-02-01";
        for by in ["banner", "zone", "day", "week", "campaign"] {
            let path = format!("/statistics/video?by={by}&{period}");
            let shown = office.client.get(&path).await.ok();
            let expected = json!({ "complete": 4, "start": 10 });
            assert_eq!(
                (&shown["total"], &shown["rows"][0]["events"]),
                (&expected, &expected),
                "{by}"
            );
        }
        let url = format!("{}/api/statistics/video/export?by=campaign&{period}", office.server.url);
        let file = office.client.http.get(url).send().await.unwrap();
        let name = file.headers()["content-disposition"].to_str().unwrap().to_owned();
        assert!(name.contains("video-2026-02-01-2026-02-01.xlsx"), "{name}");
        assert!(file.bytes().await.unwrap().starts_with(b"PK"));
        office.server.stop(&world).await;
    });
}

#[test]
fn what_was_delivered_stays_with_its_campaign() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let second = world.html_banner(&office.campaign, "second").await;
        let target = world.campaign(&office.agency, 0).await;
        let time = "2026-02-01T10:00:00";
        stat(&world, time, (office.banner.id, office.zone.id), (1000, 10), 5).await;
        stat(&world, time, (second.id, office.zone.id), (300, 3), 1).await;
        let delivered = async |id: i64| {
            client.get(&format!("/campaigns/{id}")).await.ok()["delivered_impressions"].clone()
        };
        assert_eq!(delivered(office.campaign.id).await, 1300);

        client.delete(&format!("/banners/{}", office.banner.id)).await.ok();
        let path = format!("/banners/{}/campaign", second.id);
        client.put(&path, json!({ "campaign_id": target.id })).await.ok();
        assert_eq!(delivered(office.campaign.id).await, 1300, "or it would deliver them again");
        assert_eq!(delivered(target.id).await, 0, "it has not paid for them");

        let period = "from=2026-02-01&to=2026-02-01";
        let days = client.get(&format!("/statistics?by=day&{period}")).await.ok();
        assert_eq!(
            (&days["total"]["impressions"], &days["total"]["revenue"]),
            (&json!(1300), &json!(6.0))
        );
        let campaign = office.campaign.id;
        let path = format!("/statistics?by=banner&campaign={campaign}&{period}");
        let banners = client.get(&path).await.ok();
        let expected = [(second.name.clone(), 300, 3), ("Deleted banners".into(), 1000, 10)];
        assert_eq!(rows(&banners), expected);

        // From now on it counts for the other one, also within the same hour.
        let viewer = browser();
        let seen = format!("/d/frame?bannerid={}&campaignid={}", second.id, target.id);
        eventually(async || {
            let page = office.server.get(&viewer, &seen).await.text().await.unwrap();
            let start = page.find(&format!("{}/d/view", office.server.url))?;
            let beacon = page[start..].split(['\'', '"']).next()?;
            let beacon = html_escape::decode_html_entities(beacon).into_owned();
            office.server.get(&viewer, beacon.strip_prefix(&office.server.url)?).await;
            (delivered(target.id).await != 0).then_some(())
        })
        .await;
        assert_eq!(delivered(office.campaign.id).await, 1300);
        office.server.stop(&world).await;
    });
}
