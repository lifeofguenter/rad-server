//! What lists and overviews say about the objects of an account.

mod common;

use common::{Client, World, eventually, run};
use reoxide_entity::enums::{
    AccountKind, BannerKind, BannerStatus, CampaignStatus, Permission, RevenueType,
};
use reoxide_entity::{
    account, account_user, ad_stat, banner, campaign, campaign_zone, user, website, zone,
};
use reoxide_server::admin::accounts::create_admin;
use rust_decimal::Decimal;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, EntityTrait, IntoActiveModel, PaginatorTrait};
use serde_json::{Value, json};

/// One field of every row.
fn column(rows: &Value, name: &str) -> Vec<Value> {
    rows.as_array().unwrap().iter().map(|row| row[name].clone()).collect()
}

#[test]
fn lists_show_what_belongs_to_the_account() {
    run(async |world: World| {
        let agency = world.agency().await;
        let other = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        world.user(agency.advertiser.account_id, "buyer", &[]).await;
        world.user(agency.website.account_id, "seller", &[]).await;
        let running = world.campaign(&agency, 0).await;
        let mut paused = world.campaign(&agency, 0).await.into_active_model();
        paused.status = Set(CampaignStatus::Paused);
        let paused = paused.update(&world.db).await.unwrap();
        let theirs = world.campaign(&other, 0).await;
        world.html_banner(&theirs, "theirs").await;
        world.zone(&agency).await;
        world.zone(&agency).await;
        world.zone(&other).await;

        world.html_banner(&running, "code").await;
        let picture = banner::ActiveModel {
            campaign_id: Set(paused.id),
            kind: Set(BannerKind::ExternalImage),
            status: Set(BannerStatus::Running),
            name: Set("A picture".into()),
            image_url: Set("https://cdn.example/ad.png".into()),
            session_cap: Set(3),
            ..Default::default()
        };
        picture.insert(&world.db).await.unwrap();
        let upload = banner::ActiveModel {
            campaign_id: Set(paused.id),
            kind: Set(BannerKind::Image),
            status: Set(BannerStatus::Running),
            name: Set("An upload".into()),
            file: Set("ad.png".into()),
            ..Default::default()
        };
        upload.insert(&world.db).await.unwrap();

        let server = world.serve().await;
        let anna = Client::login(&server, "anna").await;
        let buyer = Client::login(&server, "buyer").await;
        let seller = Client::login(&server, "seller").await;

        let advertisers = anna.get("/advertisers").await.ok();
        let expected = json!([{
            "id": agency.advertiser.id, "name": "Advertiser", "campaigns": 2,
            "running_campaigns": 1, "updated_at": agency.advertiser.updated_at,
        }]);
        assert_eq!(advertisers, expected, "paused campaigns are not running");
        let websites = anna.get("/websites").await.ok();
        let expected = json!([{
            "id": agency.website.id, "name": "Website", "url": "https://site.example", "zones": 2,
            "updated_at": agency.website.updated_at,
        }]);
        assert_eq!(websites, expected);
        let shown = anna.get(&format!("/websites/{}", agency.website.id)).await.ok();
        assert_eq!(shown["url"], "https://site.example");
        anna.get(&format!("/websites/{}", other.website.id)).await.fails(404);

        for client in [&anna, &buyer] {
            let banners = client.get("/banners").await.ok();
            assert_eq!(column(&banners, "name"), ["A picture", "An upload", "Banner"]);
            assert_eq!(column(&banners, "has_caps"), [true, false, false]);
            let urls = column(&banners, "image_url");
            assert_eq!(urls[0], "https://cdn.example/ad.png");
            assert_eq!(urls[1], "http://files.example/ad.png");
            assert_eq!(urls[2], Value::Null);
            let of_one = client.get(&format!("/banners?campaign_id={}", running.id)).await.ok();
            assert_eq!(column(&of_one, "name"), ["Banner"]);
            let of_others = client.get(&format!("/banners?campaign_id={}", theirs.id)).await.ok();
            assert_eq!(of_others, json!([]));
        }
        seller.get("/banners").await.fails(403);
        for path in ["/advertisers", "/websites"] {
            buyer.get(path).await.fails(403);
            seller.get(path).await.fails(403);
        }
        server.stop(&world).await;
    });
}

#[test]
fn zones_are_offered_with_what_they_have_delivered() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "code").await;
        let linked = world.zone(&agency).await;
        let free = world.zone(&agency).await;
        let mut wrong = world.zone(&agency).await.into_active_model();
        wrong.width = Set(Some(300));
        let wrong = wrong.update(&world.db).await.unwrap();
        world.link(&banner, &linked).await;
        for hour in ["10", "11"] {
            let row = ad_stat::ActiveModel {
                interval_start: Set(format!("2026-02-01T{hour}:00:00Z").parse().unwrap()),
                campaign_id: Set(campaign.id),
                banner_id: Set(banner.id),
                zone_id: Set(linked.id),
                impressions: Set(100),
                clicks: Set(2),
                conversions: Set(1),
                ..Default::default()
            };
            ad_stat::Entity::insert(row).exec_without_returning(&world.db).await.unwrap();
        }
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        for path in
            [format!("/banners/{}/zones", banner.id), format!("/campaigns/{}/zones", campaign.id)]
        {
            let offered = client.get(&path).await.ok();
            assert_eq!(column(&offered, "name"), ["Website"]);
            let mut zones = offered[0]["zones"].clone();
            if path.starts_with("/campaigns") {
                // Campaigns can be linked before they have a banner that fits.
                let unfit = zones.as_array_mut().unwrap().pop().unwrap();
                assert_eq!((&unfit["id"], &unfit["fits"]), (&json!(wrong.id), &json!(false)));
            }
            let zones = &zones;
            assert_eq!(column(zones, "id"), [linked.id, free.id], "{path}: the third is too small");
            assert_eq!(column(zones, "fits"), [true, true]);
            assert_eq!(column(zones, "impressions"), [200, 0]);
            assert_eq!(column(zones, "clicks"), [4, 0]);
            assert_eq!(column(zones, "conversions"), [2, 0]);
        }
        let of_banner = client.get(&format!("/banners/{}/zones", banner.id)).await.ok();
        assert_eq!(column(&of_banner[0]["zones"], "linked"), [true, false]);

        // Several at once, and away again.
        let path = format!("/banners/{}/zones", banner.id);
        let change = json!({ "link": [free.id], "unlink": [linked.id] });
        let result = client.put(&path, change).await.ok();
        assert_eq!((&result["linked"], &result["unlinked"]), (&json!(1), &json!(1)));
        let of_banner = client.get(&path).await.ok();
        assert_eq!(column(&of_banner[0]["zones"], "linked"), [false, true]);
        server.stop(&world).await;
    });
}

#[test]
fn zones_know_their_campaigns_and_who_could_join() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let zone = world.zone(&agency).await;
        let name = async |campaign: campaign::Model, name: &str| {
            let mut row = campaign.into_active_model();
            row.name = Set(name.into());
            row.update(&world.db).await.unwrap()
        };
        let by_banner = name(world.campaign(&agency, 0).await, "By banner").await;
        let by_campaign = name(world.campaign(&agency, 0).await, "By campaign").await;
        let free = name(world.campaign(&agency, 0).await, "Free").await;
        name(world.campaign(&agency, 0).await, "Without banners").await;
        let first = world.html_banner(&by_banner, "first").await;
        world.html_banner(&by_banner, "second").await;
        world.html_banner(&free, "third").await;
        world.link(&first, &zone).await;
        let link =
            campaign_zone::ActiveModel { campaign_id: Set(by_campaign.id), zone_id: Set(zone.id) };
        campaign_zone::Entity::insert(link).exec_without_returning(&world.db).await.unwrap();

        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let links = client.get(&format!("/zones/{}/links", zone.id)).await.ok();
        assert_eq!(column(&links, "name"), ["By banner", "By campaign"]);
        assert_eq!(column(&links, "linked"), [false, true], "whether new banners follow");
        assert_eq!(column(&links[0]["banners"], "linked"), [true, false]);
        assert_eq!(links[1]["banners"], json!([]));
        assert_eq!(column(&links, "advertiser"), ["Advertiser", "Advertiser"]);
        let candidates = client.get(&format!("/zones/{}/candidates", zone.id)).await.ok();
        assert_eq!(column(&candidates, "name"), ["By banner", "Free"], "only with banners");
        server.stop(&world).await;
    });
}

#[test]
fn probabilities_are_those_of_delivery() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let zone = world.zone(&agency).await;
        let empty = world.zone(&agency).await;
        let add = async |priority: i16, weight: i32, name: &str| {
            let mut campaign = world.campaign(&agency, priority).await.into_active_model();
            campaign.weight = Set(weight);
            campaign.revenue = Set(Some(Decimal::ONE));
            campaign.revenue_type = Set(Some(RevenueType::Cpm));
            let campaign = campaign.update(&world.db).await.unwrap();
            let mut banner = world.html_banner(&campaign, name).await.into_active_model();
            banner.name = Set(name.into());
            let banner = banner.update(&world.db).await.unwrap();
            world.link(&banner, &zone).await;
            banner
        };
        add(0, 3, "Three parts").await;
        add(0, 1, "One part").await;
        let contract = add(5, 1, "Contract").await;
        add(-1, 1, "Override").await;
        let link = reoxide_entity::banner_zone::ActiveModel {
            banner_id: Set(contract.id),
            zone_id: Set(zone.id),
            priority: Set(0.2),
            ..Default::default()
        };
        link.update(&world.db).await.unwrap();

        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let rows = client.get(&format!("/zones/{}/probabilities", zone.id)).await.ok();
        let names = ["Override", "Contract", "Three parts", "One part"];
        assert_eq!(column(&rows, "name"), names, "in the order they are tried");
        assert_eq!(column(&rows, "priority"), [-1, 5, 0, 0]);
        let chances = column(&rows, "probability");
        assert_eq!(chances[0], Value::Null, "it goes before everything else");
        let near = |chance: &Value, expected: f64| {
            let chance = chance.as_f64().unwrap();
            assert!((chance - expected).abs() < 1e-9, "{chance} instead of {expected}: {rows}");
        };
        near(&chances[1], 0.2);
        near(&chances[2], 0.6);
        near(&chances[3], 0.2);
        assert_eq!(column(&rows, "banner_caps"), [false; 4]);
        assert_eq!(column(&rows, "campaign_caps"), [false; 4]);

        let rules = json!({
            "rules": [{ "logical": "and", "type": "source", "op": "is", "value": "x" }],
            "total_cap": 2, "session_cap": 0, "block_seconds": 0,
        });
        client.put(&format!("/banners/{}/rules", contract.id), rules).await.ok();
        // Caps of a campaign are set on the campaign, so they are told apart.
        let id = rows[2]["campaign_id"].as_i64().unwrap();
        let campaign = campaign::Entity::find_by_id(id).one(&world.db).await.unwrap().unwrap();
        let mut campaign = campaign.into_active_model();
        campaign.block_seconds = Set(60);
        campaign.update(&world.db).await.unwrap();
        let rows = client.get(&format!("/zones/{}/probabilities", zone.id)).await.ok();
        assert_eq!(column(&rows, "has_rules"), [false, true, false, false]);
        assert_eq!(column(&rows, "banner_caps"), [false, true, false, false]);
        assert_eq!(column(&rows, "campaign_caps"), [false, false, true, false]);
        let none = client.get(&format!("/zones/{}/probabilities", empty.id)).await.ok();
        assert_eq!(none, json!([]));
        // A zone that delivery does not know yet has no ads either.
        let new = world.zone(&agency).await;
        let none = client.get(&format!("/zones/{}/probabilities", new.id)).await.ok();
        assert_eq!(none, json!([]));
        server.stop(&world).await;
    });
}

#[test]
fn users_are_only_found_by_those_who_may_add_them() {
    run(async |world: World| {
        let agency = world.agency().await;
        let other = world.agency().await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        world.user(agency.manager.account_id, "anna", &[Permission::SuperAccount]).await;
        world.user(agency.manager.account_id, "ben", &[]).await;
        world.user(other.manager.account_id, "hannah", &[]).await;
        world.user(other.manager.account_id, "100%", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let anna = Client::login(&server, "anna").await;
        let ben = Client::login(&server, "ben").await;
        let names = async |client: &Client, query: &str| {
            column(&client.get(&format!("/users?query={query}")).await.ok(), "username")
        };
        assert_eq!(names(&root, "ANNA").await, ["anna", "hannah"]);
        assert_eq!(names(&root, "%25").await, ["100%"], "it is no pattern");
        assert!(names(&root, "%20").await.is_empty());
        assert!(names(&anna, "hannah").await.is_empty(), "the administrator has not allowed it");

        let allowed = json!({ "security": { "link_existing_users": true } });
        root.put("/settings", allowed).await.ok();
        eventually(async || (!names(&anna, "hannah").await.is_empty()).then_some(())).await;
        ben.get("/users?query=hannah").await.fails(403);
        server.stop(&world).await;
    });
}

#[test]
fn the_first_administrator_is_created_once() {
    run(async |world: World| {
        assert!(
            create_admin(&world.db, "no spaces", "a@example.com", common::PASSWORD.as_str())
                .await
                .is_err()
        );
        create_admin(&world.db, "root", "root@example.com", common::PASSWORD.as_str())
            .await
            .unwrap();
        create_admin(&world.db, "second", "second@example.com", common::PASSWORD.as_str())
            .await
            .unwrap();
        // The first one gets a manager to work with, like with Revive's installer.
        let accounts = account::Entity::find().order_by_id_asc().all(&world.db).await.unwrap();
        let names: Vec<_> = accounts.iter().map(|account| account.name.as_str()).collect();
        assert_eq!(names, ["Administrator account", "Default manager"]);
        assert_eq!(account_user::Entity::find().count(&world.db).await.unwrap(), 3);
        assert!(
            create_admin(&world.db, "root", "x@example.com", common::PASSWORD.as_str())
                .await
                .is_err()
        );
        assert_eq!(user::Entity::find().count(&world.db).await.unwrap(), 2);
        let server = world.serve().await;
        let client = Client::login(&server, "second").await;
        assert_eq!(client.get("/session").await.ok()["account"]["kind"], "admin");
        let first = Client::login(&server, "root").await;
        assert_eq!(first.get("/session").await.ok()["account"]["name"], "Default manager");
        server.stop(&world).await;
    });
}

#[test]
fn rule_sets_are_renamed_and_copied() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let form = |name: &str| json!({ "website_id": null, "name": name, "description": "", "comments": "" });
        let set = client.post("/rule-sets", form("Evening")).await.ok()["id"].clone();
        let rules = json!([{ "logical": "and", "type": "source", "op": "is", "value": "x" }]);
        let path = format!("/rule-sets/{set}");
        client.put(&format!("{path}/rules"), json!({ "rules": rules })).await.ok();
        client.put(&path, form("  ")).await.fails(422);
        client.put(&path, form("Night")).await.ok();
        let shown = client.get(&path).await.ok();
        assert_eq!((&shown["name"], &shown["rules"]), (&json!("Night"), &rules), "rules stay");
        let copy = client.post(&format!("{path}/copies"), json!({})).await.ok()["id"].clone();
        let copied = client.get(&format!("/rule-sets/{copy}")).await.ok();
        assert_eq!((&copied["name"], &copied["rules"]), (&json!("Copy of Night"), &rules));
        let listed = client.get("/rule-sets").await.ok();
        assert_eq!(column(&listed, "name"), ["Copy of Night", "Night"]);
        server.stop(&world).await;
    });
}

#[test]
fn copies_of_websites_keep_their_zones() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        world.zone(&agency).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let path = format!("/websites/{}", agency.website.id);
        let form = json!({
            "url": "https://new.example", "name": "New name", "contact": "Someone",
            "email": "someone@example.com", "comments": "",
        });
        assert_eq!(client.put(&path, form).await.ok()["url"], "https://new.example");
        client.post(&format!("{path}/copies"), json!({})).await.ok();
        assert_eq!(website::Entity::find().count(&world.db).await.unwrap(), 2);
        assert_eq!(zone::Entity::find().count(&world.db).await.unwrap(), 2);
        server.stop(&world).await;
    });
}

#[test]
fn ads_by_ecpm_are_tried_after_contracts_and_before_the_rest() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let zone = world.zone(&agency).await;
        for (priority, name) in [(0, "Remnant"), (-2, "By eCPM"), (-1, "Override")] {
            let mut campaign = world.campaign(&agency, priority).await.into_active_model();
            campaign.revenue = Set(Some(Decimal::ONE));
            campaign.revenue_type = Set(Some(RevenueType::Cpm));
            let campaign = campaign.update(&world.db).await.unwrap();
            let mut banner = world.html_banner(&campaign, name).await.into_active_model();
            banner.name = Set(name.into());
            let banner = banner.update(&world.db).await.unwrap();
            world.link(&banner, &zone).await;
        }
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let rows = client.get(&format!("/zones/{}/probabilities", zone.id)).await.ok();
        assert_eq!(column(&rows, "name"), ["Override", "By eCPM", "Remnant"]);
        assert_eq!(column(&rows, "priority"), [-1, -2, 0]);
        server.stop(&world).await;
    });
}
