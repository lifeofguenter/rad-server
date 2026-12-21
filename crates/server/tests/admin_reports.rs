//! Statistics, conversions, preferences, settings, logs, the search and tags.

mod common;

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use chrono_tz::Tz;
use common::{Agency, Client, Server, World, browser, eventually, run};
use reoxide_entity::enums::{
    AccountKind, AuditAction, CampaignStatus, ConversionAction, ConversionStatus, Permission,
    TrackerKind, VariableMethod, VariablePurpose, VariableType, ZoneKind,
};
use reoxide_entity::{
    ad_stat, advertiser, audit_log, banner, campaign, conversion, conversion_value, manager,
    setting, tracker, tracker_variable, video_stat, zone,
};
use rust_decimal::Decimal;
use sea_orm::sea_query::{Alias, Table};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, EntityTrait, IntoActiveModel, QueryOrder,
};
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

/// A timezone in which it is noon at this moment. Tests about today use it, so that no day begins
/// while they run, whatever time it is.
fn where_it_is_noon(now: DateTime<Utc>) -> Tz {
    let ahead = 12 - i64::from(now.hour());
    // Etc/GMT-2 is two hours ahead of UTC.
    format!("Etc/GMT{:+}", -ahead).parse().unwrap()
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

/// India is half an hour off the intervals: one that starts at 23:30 ends on the next day.
#[test]
fn conversions_are_on_the_day_of_their_interval_in_every_timezone() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let office = office(&world).await;
        let client = &office.client;
        client.put("/preferences", json!({ "timezone": "Asia/Kolkata" })).await.ok();
        let shop = shop(&world, &office).await;
        let time = "2026-02-01T18:40:00";
        let id = shop.convert(&world, &office, time, ConversionStatus::Pending, true).await;
        let days = async || {
            let path = "/statistics?by=day&from=2026-02-01&to=2026-02-02";
            let answer = client.get(path).await.ok();
            let rows = answer["rows"].as_array().unwrap().iter().map(|row| {
                let number = |name: &str| row[name].as_f64().unwrap();
                let key = row["key"].as_str().unwrap().to_owned();
                (key, number("conversions"), number("pending_conversions"))
            });
            rows.filter(|(_, counted, pending)| counted + pending > 0.0).collect::<Vec<_>>()
        };
        assert_eq!(days().await, [("2026-02-01".to_owned(), 0.0, 1.0)]);
        client.put("/conversions/status", json!([{ "id": id, "status": "approved" }])).await.ok();
        assert_eq!(days().await, [("2026-02-01".to_owned(), 1.0, 0.0)], "it stays on its day");
        office.server.stop(&world).await;
    });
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
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let now = Utc::now();
        let timezone = where_it_is_noon(now);
        root.put("/preferences", json!({ "timezone": timezone.name() })).await.ok();
        let today = now.with_timezone(&timezone).date_naive();
        let on = |days: i64, time: &str| {
            let local = (today - Duration::days(days)).and_time(time.parse().unwrap());
            let utc = local.and_local_timezone(timezone).unwrap().naive_utc();
            utc.format("%Y-%m-%dT%H:%M:%S").to_string()
        };
        for (time, counts) in [
            (on(0, "00:00:00"), (5, 1)),
            (on(6, "12:00:00"), (10, 2)),
            // A week ago, but later than it is now.
            (on(7, "23:00:00"), (400, 40)),
            (on(7, "00:00:00"), (20, 3)),
            (on(13, "12:00:00"), (30, 4)),
            (on(14, "23:00:00"), (1000, 100)),
        ] {
            stat(&world, &time, ids, counts, 0).await;
        }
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
            assert_eq!(
                (&shown["previous_impressions"], &shown["previous_clicks"]),
                (&json!(50), &json!(7))
            );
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

/// The cells of a sheet of a workbook as text, row by row. Rows end with their last cell that has
/// anything in it, and dates are days since 1899-12-30.
fn sheet(file: &[u8], number: usize) -> Vec<Vec<String>> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let mut read = |name: &str| {
        let mut text = String::new();
        archive.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    let strings = read("xl/sharedStrings.xml");
    let page = read(&format!("xl/worksheets/sheet{number}.xml"));
    let item = regex::Regex::new(r"(?s)<si>(.*?)</si>").unwrap();
    let text = regex::Regex::new(r"(?s)<t[^>]*>(.*?)</t>").unwrap();
    let strings: Vec<String> = item
        .captures_iter(&strings)
        .map(|found| {
            let parts: String =
                text.captures_iter(&found[1]).map(|part| part[1].to_owned()).collect();
            html_escape::decode_html_entities(&parts).into_owned()
        })
        .collect();
    let cell = regex::Regex::new(r#"<c r="([A-Z]+)(\d+)"([^>]*?)(?:/>|>(.*?)</c>)"#).unwrap();
    let value = regex::Regex::new(r"<v>(.*?)</v>").unwrap();
    let mut rows: Vec<Vec<String>> = Vec::new();
    for found in cell.captures_iter(&page) {
        let column = found[1].bytes().fold(0, |sum, letter| sum * 26 + usize::from(letter - b'@'));
        let row = found[2].parse::<usize>().unwrap() - 1;
        let inner = found.get(4).map_or("", |inner| inner.as_str());
        let raw = value.captures(inner).map(|raw| raw[1].to_owned()).unwrap_or_default();
        let shown = if found[3].contains(r#"t="s""#) {
            strings[raw.parse::<usize>().unwrap()].clone()
        } else {
            raw
        };
        if rows.len() <= row {
            rows.resize(row + 1, Vec::new());
        }
        let cells = &mut rows[row];
        if cells.len() < column {
            cells.resize(column, String::new());
        }
        cells[column - 1] = shown;
    }
    rows
}

/// How a spreadsheet stores a day.
fn serial(day: NaiveDate) -> String {
    (day - NaiveDate::from_ymd_opt(1899, 12, 30).unwrap()).num_days().to_string()
}

fn texts(cells: &[&str]) -> Vec<String> {
    cells.iter().map(|cell| (*cell).to_owned()).collect()
}

/// The rows of a sheet from its header on.
fn table_from(rows: &[Vec<String>], header: &str) -> Vec<Vec<String>> {
    let start = rows.iter().position(|row| row.first().is_some_and(|cell| cell == header));
    rows[start.unwrap_or_else(|| panic!("no {header} in {rows:?}"))..].to_vec()
}

async fn download(office: &Office, client: &Client, path: &str) -> Vec<u8> {
    let answer = client.http.get(format!("{}/api{path}", office.server.url)).send().await.unwrap();
    assert_eq!(answer.status(), 200, "{path}");
    answer.bytes().await.unwrap().to_vec()
}

#[test]
fn reports_refuse_accounts_they_are_not_for_and_requests_without_content() {
    run(async |world: World| {
        let office = office(&world).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        world.user(office.agency.advertiser.account_id, "buyer", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let buyer = Client::login(&office.server, "buyer").await;
        let anna = &office.client;
        let period = "from=2026-02-01&to=2026-02-01";

        let path = format!("/reports/advertising-analysis?{period}&sheets=daily");
        buyer.get(&path).await.fails(403);
        let path = format!("/reports/campaign-analysis?{period}&sheets=daily");
        let problem = anna.get(&path).await.fails(422);
        assert_eq!(problem["fields"], json!({ "campaign": "Required" }));
        let path = format!("/reports/conversion-tracking?{period}&sheets=detail");
        root.get(&path).await.fails(403);
        let problem = anna.get(&format!("/reports/conversion-tracking?{period}")).await.fails(422);
        assert_eq!(problem["fields"], json!({ "sheets": "Select at least one" }));
        root.get(&format!("/conversions?{period}")).await.fails(403);

        // Administrators see totals and managers, and switch to a manager for the rest.
        let path = format!("/statistics?by=day&{period}&campaign={}", office.campaign.id);
        root.get(&path).await.fails(403);
        let problem = anna.get("/statistics?by=day&from=1969-12-31&to=2026-02-01").await.fails(422);
        assert_eq!(problem["fields"], json!({ "from": "Invalid date" }));
        office.server.stop(&world).await;
    });
}

#[test]
fn the_delivery_report_shows_how_campaigns_keep_up() {
    run(async |world: World| {
        let office = office(&world).await;
        let anna = &office.client;
        let now = Utc::now();
        // The first hour of today is over there, so today can be compared with yesterday.
        let timezone = where_it_is_noon(now);
        anna.put("/preferences", json!({ "timezone": timezone.name() })).await.ok();
        let today = now.with_timezone(&timezone).date_naive();
        let midnight = |days: i64| {
            let midnight = (today - Duration::days(days)).and_hms_opt(0, 0, 0).unwrap();
            midnight.and_local_timezone(timezone).unwrap().with_timezone(&Utc)
        };
        let add = async |advertiser_id: i64, name: &str, priority: i16, target: Option<i64>| {
            let row = campaign::ActiveModel {
                advertiser_id: Set(advertiser_id),
                name: Set(name.into()),
                status: Set(CampaignStatus::Running),
                priority: Set(priority),
                target_impressions: Set(target),
                ..Default::default()
            };
            row.insert(&world.db).await.unwrap()
        };
        let own = office.agency.advertiser.id;
        let mut behind = add(own, "Behind", 5, Some(1000)).await.into_active_model();
        behind.starts_at = Set(Some(midnight(5)));
        behind.ends_at = Set(Some(midnight(-4) + Duration::seconds(86_399)));
        let behind = behind.update(&world.db).await.unwrap();
        let mut stopped = add(own, "Override", -1, None).await.into_active_model();
        stopped.status = Set(CampaignStatus::Paused);
        let stopped = stopped.update(&world.db).await.unwrap();
        add(own, "Unstarted contract", 3, Some(500)).await;
        // Without a booking there is nothing to keep up with.
        for (name, priority) in [("Unbooked", 2), ("Dated remnant", 0)] {
            let mut dated = add(own, name, priority, None).await.into_active_model();
            dated.starts_at = Set(Some(midnight(1)));
            dated.ends_at = Set(Some(midnight(-1) + Duration::seconds(86_399)));
            dated.update(&world.db).await.unwrap();
        }
        let other = advertiser::ActiveModel {
            manager_id: Set(office.agency.manager.id),
            account_id: Set(world.account(AccountKind::Advertiser, "Other").await),
            name: Set("Other".into()),
            ..Default::default()
        };
        let other = other.insert(&world.db).await.unwrap();
        add(other.id, "Elsewhere", 0, None).await;

        let banner = world.html_banner(&behind, "x").await;
        let ids = (banner.id, office.zone.id);
        let time = |days: i64| format!("{}", midnight(days).format("%Y-%m-%dT%H:%M:%S"));
        stat(&world, &time(3), ids, (400, 0), 0).await;
        stat(&world, &time(1), ids, (100, 0), 0).await;
        stat(&world, &time(0), ids, (50, 0), 0).await;
        let targeted = world.html_banner(&stopped, "y").await;
        let rule = json!({ "logical": "and", "type": "source", "op": "is", "value": "news" });
        let rules =
            json!({ "rules": [rule], "total_cap": 0, "session_cap": 0, "block_seconds": 0 });
        anna.put(&format!("/banners/{}/rules", targeted.id), rules).await.ok();

        let first = today - Duration::days(5);
        let period = format!("from={first}&to={today}");
        let file = download(&office, anna, &format!("/reports/campaign-delivery?{period}")).await;
        let rows = sheet(&file, 1);
        assert_eq!(rows[0], ["Campaign delivery report"]);
        assert_eq!(rows[1], texts(&["Period", &format!("{first} to {today}")]));
        let table = table_from(&rows, "Campaign");
        let headers = [
            "Campaign",
            "Type",
            "Status",
            "Priority",
            "Start date",
            "End date",
            "Booked impressions",
            "Delivered impressions",
            "% complete",
            "Overall +/-",
            "Current +/-",
        ];
        assert_eq!(table[0], headers);
        // Until last night it delivered half of what was booked in half of its days, and it goes
        // on with 50 a day, as today has as many as yesterday had at this time.
        let (start, end) = (serial(first), serial(today + Duration::days(4)));
        let expected = texts(&[
            "Behind",
            "Run of site",
            "Running",
            "Contract",
            &start,
            &end,
            "1000",
            "550",
            "0.55",
            "0",
            "-0.25",
        ]);
        assert_eq!(table[1], expected);
        assert_eq!(table[2], ["Campaign", "Run of site", "Running", "Remnant", "", "", "-", "0"]);
        let (yesterday, tomorrow) =
            (serial(today - Duration::days(1)), serial(today + Duration::days(1)));
        let dated =
            ["Dated remnant", "Run of site", "Running", "Remnant", &yesterday, &tomorrow, "-", "0"];
        assert_eq!(table[3], dated);
        assert_eq!(table[4], ["Elsewhere", "Run of site", "Running", "Remnant", "", "", "-", "0"]);
        assert_eq!(table[5], ["Override", "Targeted", "Stopped", "Override", "", "", "-", "0"]);
        let unbooked =
            ["Unbooked", "Run of site", "Running", "Contract", &yesterday, &tomorrow, "-", "0"];
        assert_eq!(table[6], unbooked);
        let unstarted = ["Unstarted contract", "Run of site", "Running", "Contract", "", "", "500"];
        assert_eq!(table[7], texts(&unstarted).into_iter().chain(["0".into()]).collect::<Vec<_>>());
        assert_eq!(table.len(), 8);

        let path = format!("/reports/campaign-delivery?{period}&advertiser={}", other.id);
        let rows = sheet(&download(&office, anna, &path).await, 1);
        assert_eq!(rows[2], ["Limited to", "Other"]);
        let table = table_from(&rows, "Campaign");
        assert_eq!(
            table[1..],
            [["Elsewhere", "Run of site", "Running", "Remnant", "", "", "-", "0"]]
        );

        // Administrators get one line for each manager.
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let second = manager::ActiveModel {
            account_id: Set(world.account(AccountKind::Manager, "Second").await),
            name: Set("Second".into()),
            status: Set(reoxide_entity::enums::ManagerStatus::Active),
            ..Default::default()
        };
        second.insert(&world.db).await.unwrap();
        let root = Client::login(&office.server, "root").await;
        let path = format!("/reports/account-breakdown?{period}");
        let rows = sheet(&download(&office, &root, &path).await, 1);
        assert_eq!(rows[0], ["Account breakdown"]);
        let table = table_from(&rows, "Manager");
        assert_eq!(table[0], ["Manager", "Impressions", "Clicks", "Conversions"]);
        assert_eq!(table[1..], [["Manager", "550", "0", "0"], ["Second", "0", "0", "0"]]);
        office.server.stop(&world).await;
    });
}

struct Variables {
    total: tracker_variable::Model,
    order: tracker_variable::Model,
    colour: tracker_variable::Model,
    size: tracker_variable::Model,
}

impl Shop {
    async fn variables(&self, world: &World) -> Variables {
        let add =
            async |name: &str, description: &str, data_type: VariableType, is_unique: bool| {
                let row = tracker_variable::ActiveModel {
                    tracker_id: Set(self.tracker.id),
                    name: Set(name.into()),
                    description: Set(description.into()),
                    data_type: Set(data_type),
                    is_unique: Set(is_unique),
                    ..Default::default()
                };
                row.insert(&world.db).await.unwrap()
            };
        Variables {
            total: self.value.clone(),
            order: add("order", "", VariableType::Numeric, true).await,
            colour: add("colour", "Colour", VariableType::String, false).await,
            size: add("size", "", VariableType::String, false).await,
        }
    }

    /// A conversion five minutes after its view or click, with some values.
    async fn record(
        &self,
        world: &World,
        office: &Office,
        time: &str,
        (status, action): (ConversionStatus, ConversionAction),
        values: &[(&tracker_variable::Model, &str)],
    ) -> i64 {
        let row = conversion::ActiveModel {
            key: Set(Uuid::now_v7()),
            tracker_id: Set(self.tracker.id),
            campaign_id: Set(office.campaign.id),
            banner_id: Set(office.banner.id),
            zone_id: Set(office.zone.id),
            converted_at: Set(at(time)),
            action_at: Set(at(time) - Duration::minutes(5)),
            action: Set(action),
            window_seconds: Set(86400),
            status: Set(status),
            counted: Set(status == ConversionStatus::Approved),
            ip: Set("192.0.2.1".into()),
            country: Set("SE".into()),
            ..Default::default()
        };
        let id = row.insert(&world.db).await.unwrap().id;
        for (variable, value) in values {
            let value = conversion_value::ActiveModel {
                conversion_id: Set(id),
                variable_id: Set(variable.id),
                value: Set((*value).into()),
            };
            value.insert(&world.db).await.unwrap();
        }
        id
    }
}

#[test]
fn the_conversion_report_adds_up_what_can_be_added() {
    run(async |world: World| {
        let office = office(&world).await;
        let shop = shop(&world, &office).await;
        let v = shop.variables(&world).await;
        let approved = ConversionStatus::Approved;
        let click = (approved, ConversionAction::Click);
        let values = [(&v.total, "12.50"), (&v.order, "1001"), (&v.colour, "red"), (&v.size, "42")];
        let first = shop.record(&world, &office, "2026-02-01T10:20:00", click, &values).await;
        let view = (approved, ConversionAction::View);
        let values = [(&v.total, "7.50"), (&v.order, "1002")];
        let second = shop.record(&world, &office, "2026-02-01T11:00:00", view, &values).await;
        let pending = (ConversionStatus::Pending, ConversionAction::Click);
        let values = [(&v.total, "99")];
        let third = shop.record(&world, &office, "2026-02-01T12:00:00", pending, &values).await;

        let sheets = "connections,variables,values,detail";
        let path =
            format!("/reports/conversion-tracking?from=2026-02-01&to=2026-02-02&sheets={sheets}");
        let file = download(&office, &office.client, &path).await;
        let (first_day, second_day) = (
            serial(NaiveDate::from_ymd_opt(2026, 2, 1).unwrap()),
            serial(NaiveDate::from_ymd_opt(2026, 2, 2).unwrap()),
        );

        let by_day = sheet(&file, 1);
        assert_eq!(by_day[1], ["Period", "2026-02-01 to 2026-02-02"]);
        let table = table_from(&by_day, "Shop");
        let headers = [
            "Date",
            "Total",
            "Ignored",
            "Pending",
            "On hold",
            "Approved",
            "Disapproved",
            "Duplicate",
        ];
        assert_eq!(table[1], headers);
        assert_eq!(table[2], texts(&[&first_day, "3", "0", "1", "0", "2", "0", "0"]));
        assert_eq!(table[3], texts(&[&second_day, "0", "0", "0", "0", "0", "0", "0"]));

        // Order numbers are numbers, but adding them up means nothing.
        let sums = sheet(&file, 2);
        let table = table_from(&sums, "Shop");
        assert_eq!(table[1], ["Date", "Conversions", "total - total", "total - average"]);
        assert_eq!(table[2], texts(&[&first_day, "2", "20", "10"]));
        assert_eq!(table[3], texts(&[&second_day, "0", "0", "0"]));

        let by_value = sheet(&file, 3);
        let colour = table_from(&by_value, "Shop - Colour");
        assert_eq!(colour[1], ["Value", "Conversions", "total - total", "total - average"]);
        assert_eq!(colour[2..4], [["", "1", "7.5", "7.5"], ["red", "1", "12.5", "12.5"]]);
        let size = table_from(&by_value, "Shop - size");
        assert_eq!(size[2..4], [["", "1", "7.5", "7.5"], ["42", "1", "12.5", "12.5"]]);
        let titles: Vec<_> = by_value.iter().filter(|row| row.len() == 1).collect();
        assert_eq!(titles.len(), 3, "the report title and two tables: {by_value:?}");

        let detail = sheet(&file, 4);
        let table = table_from(&detail, "Shop");
        let mut headers =
            texts(&["Conversion ID", "Date / time", "total", "order", "Colour", "size"]);
        headers.extend(texts(&[
            "Status",
            "Comment",
            "Advertiser",
            "Tracker",
            "Campaign",
            "Banner",
            "Website",
            "Zone",
            "Type",
            "Date / time of view or click",
            "IP address",
            "Country",
            "Language",
            "Host name",
            "Operating system",
            "Browser",
            "Delay",
        ]));
        assert_eq!(table[1], headers);
        let row = |id: i64, cells: &[&str], status: &str, action: &str| {
            let mut row = vec![id.to_string()];
            row.push(String::new());
            row.extend(texts(cells));
            row.extend(texts(&[status, "", "Advertiser", "Shop", "Campaign", "Banner"]));
            row.extend(texts(&["Website", "Zone", action, "", "192.0.2.1", "SE"]));
            row.extend(texts(&["", "", "", "", "0d 0h 5m 0s"]));
            row
        };
        let without_times = |mut row: Vec<String>| {
            row[1] = String::new();
            row[15] = String::new();
            row
        };
        let rows: Vec<_> = table[2..5].iter().cloned().map(without_times).collect();
        // Numbers are numbers only where the variable says so.
        assert_eq!(rows[0], row(first, &["12.5", "1001", "red", "42"], "Approved", "Click"));
        assert_eq!(rows[1], row(second, &["7.5", "1002", "", ""], "Approved", "View"));
        assert_eq!(rows[2], row(third, &["99", "", "", ""], "Pending", "Click"));
        assert_eq!(table.len(), 5);
        office.server.stop(&world).await;
    });
}

#[test]
fn a_conversion_report_has_a_limit() {
    run(async |world: World| {
        // Maintenance would take a while to look at all of them.
        world.postpone_maintenance().await;
        let office = office(&world).await;
        let shop = shop(&world, &office).await;
        let time = at("2026-02-01T10:00:00");
        let row = |_| conversion::ActiveModel {
            key: Set(Uuid::now_v7()),
            tracker_id: Set(shop.tracker.id),
            campaign_id: Set(office.campaign.id),
            banner_id: Set(office.banner.id),
            zone_id: Set(office.zone.id),
            converted_at: Set(time),
            action_at: Set(time),
            action: Set(ConversionAction::Click),
            window_seconds: Set(86400),
            status: Set(ConversionStatus::Pending),
            processed: Set(true),
            ..Default::default()
        };
        // Eleven columns of each fit into one statement.
        for _ in 0..40 {
            let rows: Vec<_> = (0..5000).map(row).collect();
            conversion::Entity::insert_many(rows).exec_without_returning(&world.db).await.unwrap();
        }
        conversion::Entity::insert(row(0)).exec_without_returning(&world.db).await.unwrap();
        let path = "/reports/conversion-tracking?from=2026-02-01&to=2026-02-01&sheets=detail";
        let problem = office.client.get(path).await.fails(422);
        assert_eq!(
            problem["fields"],
            json!({ "from": "Too many conversions. Choose a shorter period" })
        );
        office.server.stop(&world).await;
    });
}

#[test]
fn statistics_show_the_columns_that_are_counted() {
    run(async |world: World| {
        let office = office(&world).await;
        let anna = &office.client;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let shop = shop(&world, &office).await;
        let view = (ConversionStatus::Approved, ConversionAction::View);
        shop.record(&world, &office, "2026-02-02T10:20:00", view, &[]).await;
        stat(&world, "2026-02-02T10:00:00", (office.banner.id, office.zone.id), (200, 4), 3).await;
        let all = [
            "requests",
            "impressions",
            "clicks",
            "ctr",
            "conversions",
            "pending_conversions",
            "impression_sr",
            "click_sr",
            "revenue",
            "basket_value",
            "items",
            "ecpm",
            "ecpc",
            "ecps",
        ];
        anna.put("/preferences", json!({ "statistics_columns": all })).await.ok();
        let logging = json!({ "logging": { "requests": true, "conversions": false } });
        root.put("/settings", logging).await.ok();
        let period = "from=2026-02-01&to=2026-02-03";
        let shown = anna.get(&format!("/statistics?by=day&{period}")).await.ok();
        let without = ["requests", "impressions", "clicks", "ctr", "revenue", "ecpm", "ecpc"];
        assert_eq!(shown["columns"], json!(without));
        root.put("/settings", json!({ "logging": { "conversions": true } })).await.ok();
        let shown = anna.get(&format!("/statistics?by=day&{period}")).await.ok();
        assert_eq!(shown["columns"], json!(all));
        assert_eq!(shown["total"]["impression_sr"], 0.005, "one conversion after 200 views");

        let path = format!("/statistics/export?by=day&{period}");
        let rows = sheet(&download(&office, anna, &path).await, 1);
        let table = table_from(&rows, "Day");
        let headers = [
            "Day",
            "Requests",
            "Impressions",
            "Clicks",
            "CTR",
            "Conversions",
            "Pending conversions",
            "Impression SR",
            "Click SR",
            "Revenue",
            "Basket value",
            "Number of items",
            "eCPM",
            "eCPC",
            "eCPS",
        ];
        assert_eq!(table[0], headers);
        let day = serial(NaiveDate::from_ymd_opt(2026, 2, 2).unwrap());
        let figures =
            ["0", "200", "4", "0.02", "0", "0", "0.005", "0", "3", "0", "0", "15", "0.75", "0"];
        assert_eq!(table[2][0], day);
        assert_eq!(table[2][1..], figures);
        assert_eq!(table[4][0], "Total");
        assert_eq!(table[4][1..], figures);

        // Every breakdown names its first column.
        let first = async |by: &str| {
            let path = format!("/statistics/export?by={by}&{period}");
            let rows = sheet(&download(&office, anna, &path).await, 1);
            let start =
                rows.iter().position(|row| row.get(1).is_some_and(|cell| cell == "Requests"));
            let table = rows[start.unwrap()..].to_vec();
            (table[0][0].clone(), table[1][0].clone())
        };
        assert_eq!(first("hour").await, ("Hour".into(), "00:00 - 00:59".into()));
        assert_eq!(first("week").await, ("Week".into(), "2026-01-26".into()));
        assert_eq!(first("month").await, ("Month".into(), "2026-02".into()));
        assert_eq!(first("weekday").await, ("Day of week".into(), "Monday".into()));
        assert_eq!(first("advertiser").await, ("Advertiser".into(), "Advertiser".into()));
        office.server.stop(&world).await;
    });
}

#[test]
fn statistics_can_be_narrowed_to_an_advertiser_or_a_website() {
    run(async |world: World| {
        let office = office(&world).await;
        let anna = &office.client;
        stat(&world, "2026-02-01T10:00:00", (office.banner.id, office.zone.id), (100, 1), 0).await;
        let period = "from=2026-02-01&to=2026-02-01";
        let (advertiser, website) = (office.agency.advertiser.id, office.agency.website.id);

        let path = format!("/statistics?by=day&{period}&advertiser={advertiser}");
        let shown = anna.get(&path).await.ok();
        let crumb = json!([{ "kind": "advertiser", "id": advertiser, "name": "Advertiser" }]);
        assert_eq!((&shown["path"], &shown["total"]["impressions"]), (&crumb, &json!(100)));
        let path = format!("/statistics?by=day&{period}&website={website}");
        let shown = anna.get(&path).await.ok();
        let crumb = json!([{ "kind": "website", "id": website, "name": "Website" }]);
        assert_eq!((&shown["path"], &shown["total"]["impressions"]), (&crumb, &json!(100)));

        // Ads by space and space by ads only list what met.
        let path = format!("/statistics?by=advertiser&{period}&website={website}");
        assert_eq!(rows(&anna.get(&path).await.ok()), [("Advertiser".into(), 100, 1)]);
        let path = format!("/statistics?by=website&{period}&advertiser={advertiser}");
        assert_eq!(rows(&anna.get(&path).await.ok()), [("Website".into(), 100, 1)]);

        // An advertiser learns the name of a website only from its own statistics.
        world.user(office.agency.advertiser.account_id, "buyer", &[]).await;
        let buyer = Client::login(&office.server, "buyer").await;
        let path = format!("/statistics?by=day&{period}&website={website}");
        assert_eq!(buyer.get(&path).await.ok()["path"][0]["name"], "Website");
        office.server.stop(&world).await;
    });
}

#[test]
fn video_exports_count_days_without_video() {
    run(async |world: World| {
        let office = office(&world).await;
        let row = video_stat::ActiveModel {
            interval_start: Set(at("2026-02-01T10:00:00")),
            campaign_id: Set(office.campaign.id),
            banner_id: Set(office.banner.id),
            zone_id: Set(office.zone.id),
            event: Set("start".into()),
            count: Set(4),
        };
        video_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
        let path = "/statistics/video/export?by=day&from=2026-02-01&to=2026-02-02";
        let rows = sheet(&download(&office, &office.client, path).await, 1);
        let table = table_from(&rows, "Day");
        assert_eq!(table[0][15], "Completion rate");
        let mut nothing = vec!["2026-02-02".to_owned(), "0".to_owned()];
        nothing.extend(["0"; 14].map(str::to_owned));
        assert_eq!(table[2], nothing);
        office.server.stop(&world).await;
    });
}

#[test]
fn conversions_say_where_they_came_from_as_far_as_that_is_no_secret() {
    run(async |world: World| {
        let office = office(&world).await;
        let shop = shop(&world, &office).await;
        let click = (ConversionStatus::Approved, ConversionAction::Click);
        let first = shop.record(&world, &office, "2026-02-01T10:00:00", click, &[]).await;
        let direct = shop.record(&world, &office, "2026-02-01T11:00:00", click, &[]).await;
        let mut row = conversion::Entity::find_by_id(direct).one(&world.db).await.unwrap();
        let mut row = row.take().unwrap().into_active_model();
        row.zone_id = Set(0);
        row.update(&world.db).await.unwrap();
        world.user(office.agency.advertiser.account_id, "buyer", &[]).await;
        world.user(office.agency.website.account_id, "site", &[]).await;
        let buyer = Client::login(&office.server, "buyer").await;
        let site = Client::login(&office.server, "site").await;
        let names = async |client: &Client, order: &str| {
            let path = format!("/conversions?from=2026-02-01&to=2026-02-01{order}");
            let list = client.get(&path).await.ok();
            let rows = list["rows"].as_array().unwrap().iter();
            let names = rows.map(|row| {
                let name = |field: &str| row[field].as_str().unwrap_or("-").to_owned();
                let names = [name("tracker"), name("campaign"), name("banner")];
                (row["id"].as_i64().unwrap(), names, [name("website"), name("zone")])
            });
            names.collect::<Vec<_>>()
        };
        let own = [String::from("Shop"), "Campaign".into(), "Banner".into()];
        let place = [String::from("Website"), "Zone".into()];
        let nowhere = [String::from("-"), "-".into()];
        let expected = [(first, own.clone(), place), (direct, own.clone(), nowhere.clone())];
        assert_eq!(names(&buyer, "&oldest_first=true").await, expected);

        let mut campaign = office.campaign.clone().into_active_model();
        campaign.anonymous = Set(true);
        campaign.update(&world.db).await.unwrap();
        let (website, zone) = (office.agency.website.id, office.zone.id);
        let hidden = [format!("Hidden website {website}"), format!("Hidden zone {zone}")];
        let expected = [(direct, own.clone(), nowhere), (first, own, hidden)];
        assert_eq!(names(&buyer, "").await, expected);
        let (tracker, campaign, banner) = (shop.tracker.id, office.campaign.id, office.banner.id);
        let secret = [
            format!("Hidden tracker {tracker}"),
            format!("Hidden campaign {campaign}"),
            format!("Hidden banner {banner}"),
        ];
        let seen = names(&site, "").await;
        assert_eq!(seen, [(first, secret, [String::from("Website"), "Zone".into()])]);
        office.server.stop(&world).await;
    });
}

#[test]
fn direct_tags_name_ads_when_they_are_offered() {
    run(async |world: World| {
        let office = office(&world).await;
        let anna = &office.client;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        root.put("/settings", json!({ "delivery": { "offer_direct": true } })).await.ok();
        let (banner, campaign) = (office.banner.id, office.campaign.id);
        let code = |answer: Value| answer["code"].as_str().unwrap().to_owned();

        let tag = code(anna.get(&format!("/tags/iframe?bannerid={banner}")).await.ok());
        assert!(tag.contains(&format!("/d/frame?bannerid={banner}&amp;cb=")), "{tag}");
        assert!(tag.contains(" width=\"468\" height=\"60\""), "the size of the banner: {tag}");
        let tag = code(anna.get(&format!("/tags/iframe?campaignid={campaign}")).await.ok());
        assert!(tag.contains(&format!("/d/frame?campaignid={campaign}&amp;cb=")), "{tag}");
        assert!(!tag.contains(" width="), "campaigns have no size: {tag}");
        let tag = code(anna.get("/tags/image?what=468x60").await.ok());
        assert!(tag.contains("/d/image?what=468x60&amp;cb="), "{tag}");
        let problem = anna.get("/tags/image?bannerid=0").await.fails(422);
        assert_eq!(problem["fields"], json!({ "what": "Required" }));

        // Mail programs keep no cookies, so only a banner is found again by the click.
        let path = format!("/tags/email?campaignid={campaign}");
        let problem = anna.get(&path).await.fails(422);
        assert_eq!(problem["fields"], json!({ "bannerid": "Required" }));
        let tag = code(anna.get(&format!("/tags/email?bannerid={banner}")).await.ok());
        assert!(tag.contains(&format!("/d/click?bannerid={banner}\"")), "{tag}");
        anna.get("/tags/vast?what=468x60").await.fails(403);

        let other = world.agency().await;
        let theirs = world.campaign(&other, 0).await;
        let their_banner = world.html_banner(&theirs, "x").await;
        anna.get(&format!("/tags/image?bannerid={}", their_banner.id)).await.fails(404);
        anna.get(&format!("/tags/image?campaignid={}", theirs.id)).await.fails(404);
        world.user(office.agency.advertiser.account_id, "buyer", &[]).await;
        let buyer = Client::login(&office.server, "buyer").await;
        buyer.get(&format!("/tags/image?bannerid={banner}")).await.fails(403);

        root.put("/settings", json!({ "banners": { "disabled_tags": ["popup"] } })).await.ok();
        anna.get("/tags/popup?what=468x60").await.fails(409);
        office.server.stop(&world).await;
    });
}

#[test]
fn tags_for_whole_websites_leave_out_what_pages_cannot_show() {
    run(async |world: World| {
        let office = office(&world).await;
        let anna = &office.client;
        let website = office.agency.website.id;
        let zone = async |name: &str, kind: ZoneKind| {
            let row = zone::ActiveModel {
                website_id: Set(website),
                name: Set(name.into()),
                kind: Set(kind),
                ..Default::default()
            };
            row.insert(&world.db).await.unwrap()
        };
        let popup = zone("A popup", ZoneKind::Popup).await;
        zone("Newsletter", ZoneKind::Email).await;
        zone("Player", ZoneKind::VideoInline).await;
        let tags = anna.get(&format!("/websites/{website}/tags/page?source=news")).await.ok();
        let header = tags["header"].as_str().unwrap();
        let script = format!("{}/d/page.js?id={website}", office.server.url);
        let expected = format!(
            "<script>var reoxideSource = \"news\";</script>\n<script src=\"{script}\"></script>"
        );
        assert_eq!(header, expected);
        let codes: Vec<_> =
            tags["zones"].as_array().unwrap().iter().map(|zone| &zone["code"]).collect();
        let popup = format!("<script>reoxideShowPopup('{}');</script>", popup.id);
        let zone = format!("<script>reoxideShow('{}');</script>", office.zone.id);
        assert_eq!(codes, [&json!(popup), &json!(zone)]);
        office.server.stop(&world).await;
    });
}

#[test]
fn pages_of_the_server_show_zones_of_every_kind() {
    run(async |world: World| {
        let agency = world.agency().await;
        let url = "http://ads.example";
        let (app, _task) = reoxide_server::app::App::start(world.options(url).await).await.unwrap();
        let zone = async |kind: ZoneKind| {
            let row = zone::ActiveModel {
                website_id: Set(agency.website.id),
                name: Set("Zone".into()),
                kind: Set(kind),
                width: Set(Some(468)),
                height: Set(Some(60)),
                ..Default::default()
            };
            row.insert(&world.db).await.unwrap()
        };
        let code = async |kind: ZoneKind| {
            let zone = zone(kind).await;
            let code = reoxide_server::admin::tags::page_code(&app, &zone);
            assert!(!code.contains("INSERT_RANDOM_NUMBER_HERE"), "{code}");
            (zone.id, code)
        };
        let (id, layer) = code(ZoneKind::Interstitial).await;
        assert!(layer.starts_with(&format!("<script src=\"{url}/d/layer.js?zoneid={id}&amp;cb=")));
        let (id, popup) = code(ZoneKind::Popup).await;
        assert!(popup.starts_with(&format!("<script src=\"{url}/d/popup.js?zoneid={id}&amp;cb=")));
        let (id, email) = code(ZoneKind::Email).await;
        let link = format!("<a href=\"{url}/d/click?zoneid={id}\" target=\"_blank\">");
        assert!(email.starts_with(&format!("{link}<img src=\"{url}/d/image?zoneid={id}&amp;cb=")));
    });
}

#[test]
fn the_audit_log_can_be_narrowed_to_days_and_objects() {
    run(async |world: World| {
        let office = office(&world).await;
        let agency = &office.agency;
        let (buyer, site) = (Some(agency.advertiser.account_id), Some(agency.website.account_id));
        let entry = async |time: &str, (context, id, parent): (&str, i64, i64), accounts| {
            let (advertiser_account_id, website_account_id) = accounts;
            let row = audit_log::ActiveModel {
                at: Set(at(time)),
                username: Set("anna".into()),
                account_id: Set(agency.manager.account_id),
                advertiser_account_id: Set(advertiser_account_id),
                website_account_id: Set(website_account_id),
                action: Set(AuditAction::Create),
                context: Set(context.into()),
                context_id: Set(id),
                parent_id: Set(Some(parent)),
                details: Set(json!({ "name": context, "fields": {} })),
                ..Default::default()
            };
            row.insert(&world.db).await.unwrap().id
        };
        let campaign = ("campaign", office.campaign.id, agency.advertiser.id);
        // In Tokyo, the first is on 1 March, the next two on the 2nd and the banner on the 3rd.
        let before = entry("2026-03-01T14:30:00", campaign, (buyer, None)).await;
        let first = entry("2026-03-01T15:30:00", campaign, (buyer, None)).await;
        let zone = ("zone", office.zone.id, agency.website.id);
        let last = entry("2026-03-02T14:30:00", zone, (None, site)).await;
        let banner = ("banner", office.banner.id, office.campaign.id);
        let after = entry("2026-03-02T15:30:00", banner, (buyer, None)).await;
        let link = ("campaign_zones", office.campaign.id, agency.advertiser.id);
        let linked = entry("2026-03-05T12:00:00", link, (buyer, site)).await;

        let tokyo = Client::with_headers(&office.server, &[("x-timezone", "Asia/Tokyo")]);
        tokyo.log_in(&office.server, "anna").await;
        let ids = async |query: String| {
            let log = tokyo.get(&format!("/audit?{query}")).await.ok();
            let rows = log["rows"].as_array().unwrap().iter();
            rows.map(|row| row["id"].as_i64().unwrap()).collect::<Vec<_>>()
        };
        let days = "from=2026-03-02&to=2026-03-02";
        assert_eq!(ids(days.into()).await, [last, first]);
        assert_eq!(ids(format!("{days}&oldest_first=true")).await, [first, last]);
        let id = agency.advertiser.id;
        assert_eq!(ids(format!("advertiser={id}")).await, [linked, after, first, before]);
        assert_eq!(ids(format!("website={}", agency.website.id)).await, [linked, last]);
        let id = office.campaign.id;
        assert_eq!(ids(format!("campaign={id}")).await, [linked, after, first, before]);
        assert_eq!(ids(format!("zone={}", office.zone.id)).await, [last]);
        // Managers know the names of all campaigns.
        let log = tokyo.get("/audit?per_page=1").await.ok();
        assert_eq!(log["rows"][0]["name"], "campaign_zones");

        let other = world.agency().await;
        let theirs = world.zone(&other).await;
        tokyo.get(&format!("/audit?advertiser={}", other.advertiser.id)).await.fails(404);
        tokyo.get(&format!("/audit?website={}", other.website.id)).await.fails(404);
        tokyo.get(&format!("/audit?zone={}", theirs.id)).await.fails(404);
        office.server.stop(&world).await;
    });
}

#[test]
fn objects_of_every_kind_open_in_the_account_they_belong_to() {
    run(async |world: World| {
        let office = office(&world).await;
        let agency = &office.agency;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let shop = shop(&world, &office).await;
        for (kind, id) in [
            ("advertiser", agency.advertiser.id),
            ("tracker", shop.tracker.id),
            ("banner", office.banner.id),
            ("website", agency.website.id),
            ("zone", office.zone.id),
        ] {
            root.put("/session/account", json!({ "account_id": admin })).await.ok();
            let current = root.put("/session/object", json!({ "kind": kind, "id": id })).await;
            assert_eq!(current.ok()["account"]["id"], agency.manager.account_id, "{kind}");
        }
        for kind in ["campaign", "tracker", "banner", "website", "zone", "rule_set"] {
            let gone = json!({ "kind": kind, "id": 0 });
            root.put("/session/object", gone).await.fails(404);
        }

        // Only managers and administrators search.
        world.user(agency.advertiser.account_id, "buyer", &[]).await;
        let buyer = Client::login(&office.server, "buyer").await;
        buyer.get("/search?query=Campaign").await.fails(403);
        assert_eq!(office.client.get("/search?query=%20").await.ok(), json!([]));

        office.client.post("/maintenance/cache", json!({})).await.fails(403);
        root.put("/session/account", json!({ "account_id": admin })).await.ok();
        let answer = root.post("/maintenance/cache", json!({})).await;
        assert_eq!(answer.status, 202);
        office.server.stop(&world).await;
    });
}

#[test]
fn preferences_show_the_timezone_of_the_browser_until_one_is_chosen() {
    run(async |world: World| {
        let office = office(&world).await;
        let client = &office.client;
        let url = format!("{}/api/preferences", office.server.url);
        let in_tokyo = async || {
            let request = client.http.get(&url).header("x-timezone", "Asia/Tokyo");
            client.send(request).await.ok()["values"]["timezone"].clone()
        };
        assert_eq!(in_tokyo().await, "Asia/Tokyo");
        client.put("/preferences", json!({ "timezone": "Europe/Stockholm" })).await.ok();
        assert_eq!(in_tokyo().await, "Europe/Stockholm");
        office.server.stop(&world).await;
    });
}

#[test]
fn settings_are_kept_when_they_cannot_be_used_at_once() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        // The database fails after they are saved: here for what delivery reads besides them.
        let rename = async |from: &str, to: &str| {
            let rename = Table::rename().table(Alias::new(from), Alias::new(to)).to_owned();
            world.db.execute(&rename).await.unwrap();
        };
        rename("banner_zones", "away").await;
        let change = json!({ "interface": { "application_name": "Adverts" } });
        let saved = root.put("/settings", change).await.ok();
        rename("away", "banner_zones").await;
        assert_eq!(saved["settings"]["interface"]["application_name"], "Adverts");
        assert!(common::LOG.lock().contains("new settings are used with the next change"));
        let shown = eventually(async || {
            let shown = root.get("/session").await.ok();
            (shown["features"]["name"] == "Adverts").then_some(shown)
        });
        shown.await;
        server.stop(&world).await;
    });
}

#[test]
fn settings_are_changed_by_group() {
    run(async |world: World| {
        let office = office(&world).await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let root = Client::login(&office.server, "root").await;
        let problem = root.put("/settings", json!({ "nothing": {} })).await.fails(400);
        assert_eq!(problem["message"], "There is no setting nothing");
        let problem = root.put("/settings", json!({ "priority": 30 })).await.fails(400);
        assert_eq!(problem["message"], "There is no setting priority");
        root.put("/settings", json!({ "priority": { "interval_minutes": 30 } })).await.ok();
        let shown = root.get("/settings").await.ok();
        assert_eq!(shown["settings"]["priority"]["interval_minutes"], 30);

        // Statistics, forecasts and prices go by the length that their rows were counted in.
        let row = ad_stat::ActiveModel {
            interval_start: Set("2026-12-16T09:30:00Z".parse().unwrap()),
            campaign_id: Set(1),
            banner_id: Set(1),
            zone_id: Set(1),
            impressions: Set(1),
            ..Default::default()
        };
        ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
        let change = json!({ "priority": { "interval_minutes": 15, "ratio_days": 2 } });
        let problem = root.put("/settings", change).await.fails(422);
        assert_eq!(problem["fields"]["interval_minutes"], "Fixed once something is counted");
        let same = json!({ "priority": { "interval_minutes": 30, "ratio_days": 2 } });
        root.put("/settings", same).await.ok();
        office.server.stop(&world).await;
    });
}
