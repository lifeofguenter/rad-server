//! A new installation: the first administrator, and timezones that nobody has to look for.

mod common;

use common::{Client, PASSWORD, Server, World, eventually, password_of, run, waiting_for_locks};
use redis::AsyncCommands;
use reoxide_entity::enums::{AccountKind, ZoneKind};
use reoxide_entity::{
    account, account_preference, account_user, banner, campaign, manager, user, zone,
};
use reoxide_server::admin::accounts::{create_admin, lock_administrators};
use reoxide_server::app::App;
use reoxide_server::sample;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, EntityTrait, PaginatorTrait, QueryOrder, TransactionTrait,
};
use serde_json::{Value, json};

/// The code at the end of the link that a server has logged, if it has.
fn code(server: &Server) -> Option<String> {
    let start = format!("{}/setup/", server.url);
    let log = server.log();
    let (_, rest) = log.split_once(&start)?;
    Some(rest.chars().take_while(char::is_ascii_hexdigit).collect())
}

fn first(username: &str) -> Value {
    json!({
        "username": username, "email": format!("{}@example.com", username.trim()),
        "password": PASSWORD.as_str(),
        "timezone": "Europe/Stockholm",
    })
}

async fn timezone_of(world: &World, account_id: i64) -> Option<Value> {
    let key = (account_id, "timezone".to_owned());
    let row = account_preference::Entity::find_by_id(key).one(&world.db).await.unwrap();
    row.map(|row| row.value)
}

#[test]
fn the_first_administrator_comes_from_the_link_in_the_log() {
    run(async |world: World| {
        let bucket = world.bucket().await;
        let server = world.serve_with(|options| bucket.use_it(options)).await;
        let client = Client::new(&server);
        assert_eq!(client.get("/start").await.ok()["needs_setup"], true);
        let code = code(&server).expect("a link in the log");
        assert_eq!(code.len(), 64);
        let path = format!("/setup/{code}");
        let check = client.get(&path).await.ok();
        for part in ["postgres", "redis", "storage"] {
            assert_eq!(check[part], Value::Null, "{check}");
        }
        assert!(check["timezones"].as_array().unwrap().contains(&json!("Europe/Stockholm")));

        let wrong = |name: &str, value: &str| {
            let mut form = first("root");
            form[name] = json!(value);
            form
        };
        for (name, value) in [
            ("username", "no spaces"),
            ("username", " "),
            ("email", "nobody"),
            ("password", "short"),
            ("timezone", "Mars/Base"),
        ] {
            let problem = client.post(&path, wrong(name, value)).await.fails(422);
            assert!(problem["fields"][name].is_string(), "{name}: {problem}");
        }
        assert_eq!(user::Entity::find().count(&world.db).await.unwrap(), 0);

        let half = client.post(&path, first(" root ")).await.ok();
        assert_eq!((&half["username"], &half["is_new"]), (&json!("root"), &json!(true)));
        client.get("/session").await.fails(401);
        let current = client.second_half(&server, &half).await;
        assert_eq!(current["account"]["name"], "Default manager");
        assert_eq!(current["account"]["kind"], "manager");
        assert_eq!(current["is_admin"], true);
        assert_eq!(current["preferences"]["timezone"], "Europe/Stockholm", "inherited");
        // What the administrator came for.
        let advertiser = json!({
            "name": "Shop", "contact": "Sam", "email": "s@example.com", "report": false,
            "report_interval": 7, "report_status_changes": false, "one_campaign_per_page": false,
            "comments": "",
        });
        client.post("/advertisers", advertiser).await.ok();
        let website = json!({
            "name": "News", "url": "https://news.example", "contact": "Wendy",
            "email": "w@example.com", "comments": "",
        });
        let website = client.post("/websites", website).await.ok()["id"].clone();
        let zone = json!({
            "website_id": website, "name": "Top", "description": "", "kind": "banner",
            "width": 468, "height": 60, "comments": "",
        });
        client.post("/zones", zone).await.ok();
        let accounts = account::Entity::find().order_by_asc(account::Column::Id);
        let accounts = accounts.all(&world.db).await.unwrap();
        assert_eq!(accounts[0].kind, AccountKind::Admin);
        assert_eq!(timezone_of(&world, accounts[0].id).await, Some(json!("Europe/Stockholm")));
        assert_eq!(timezone_of(&world, accounts[1].id).await, None);

        // The link is of no use any more, also to those who still have it.
        assert_eq!(client.get("/start").await.ok()["needs_setup"], false);
        Client::new(&server).get(&path).await.fails(409);
        Client::new(&server).post(&path, first("second")).await.fails(409);
        server.stop(&world).await;
        let again = world.serve().await;
        assert_eq!(self::code(&again), None, "no link once there is an administrator");
        Client::new(&again).post(&path, first("second")).await.fails(409);
        assert_eq!(user::Entity::find().count(&world.db).await.unwrap(), 1);
        again.stop(&world).await;
    });
}

#[test]
fn nobody_gets_in_without_the_code() {
    run(async |world: World| {
        let server = world.serve().await;
        let right = code(&server).unwrap();
        let from = |address: &str| Client::with_headers(&server, &[("x-forwarded-for", address)]);
        let stranger = from("203.0.113.1");
        stranger.post("/setup", first("root")).await.fails(404);
        for attempt in 0..10 {
            let code = format!("{attempt:064x}");
            stranger.post(&format!("/setup/{code}"), first("root")).await.fails(409);
        }
        stranger.post(&format!("/setup/{right}"), first("root")).await.fails(429);
        assert_eq!(user::Entity::find().count(&world.db).await.unwrap(), 0);
        // Neither the code nor the link is in the database.
        let keys: Vec<String> = world.redis.clone().keys("setup:*").await.unwrap();
        assert_eq!(keys.len(), 1);
        assert!(!keys[0].contains(&right));
        let left: i64 = world.redis.clone().ttl(&keys[0]).await.unwrap();
        assert!((1..=86400).contains(&left), "{left}");
        // Whoever has the link is not stopped by them.
        from("203.0.113.2").post(&format!("/setup/{right}"), first("root")).await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn what_does_not_work_is_shown() {
    run(async |world: World| {
        // There is no storage at this address.
        let broken = |options: &mut reoxide_server::options::Options| {
            options.storage.s3_endpoint = Some("http://127.0.0.1:1".into());
            options.storage.s3_access_key_id = Some("x".into());
            options.storage.s3_secret_access_key = Some("x".into());
        };
        let server = world.serve_with(broken).await;
        let path = format!("/setup/{}", code(&server).unwrap());
        let check = Client::new(&server).get(&path).await.ok();
        assert!(check["storage"].as_str().is_some_and(|text| !text.is_empty()), "{check}");
        assert_eq!((&check["postgres"], &check["redis"]), (&Value::Null, &Value::Null));
        server.stop(&world).await;
    });
}

#[test]
fn of_two_people_one_becomes_the_administrator() {
    run(async |world: World| {
        // Two servers, as each has its own idea of whether there is an administrator.
        let (one, two) = tokio::join!(world.serve(), world.serve());
        let paths = [&one, &two].map(|server| format!("/setup/{}", code(server).unwrap()));
        let clients = [Client::new(&one), Client::new(&two), Client::new(&one), Client::new(&two)];
        let names = ["ada", "ben", "cia", "dan"];
        let attempts = clients.iter().zip(names).enumerate().map(|(at, (client, name))| {
            let path = &paths[at / 2];
            async move { client.post(path, first(name)).await.status }
        });
        let mut statuses = futures_util::future::join_all(attempts).await;
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 409, 409, 409]);
        assert_eq!(user::Entity::find().count(&world.db).await.unwrap(), 1);
        assert_eq!(account::Entity::find().count(&world.db).await.unwrap(), 2);
        assert_eq!(account_user::Entity::find().count(&world.db).await.unwrap(), 2);
        assert_eq!(manager::Entity::find().count(&world.db).await.unwrap(), 1);
        for client in &clients {
            for path in &paths {
                client.get(path).await.fails(409);
            }
        }
        one.stop(&world).await;
        two.stop(&world).await;
    });
}

#[test]
fn the_command_line_closes_the_page_too() {
    run(async |world: World| {
        let server = world.serve().await;
        let path = format!("/setup/{}", code(&server).unwrap());
        create_admin(&world.db, "root", "root@example.com", PASSWORD.as_str()).await.unwrap();
        Client::new(&server).get(&path).await.fails(409);
        Client::new(&server).post(&path, first("thief")).await.fails(409);
        assert_eq!(Client::new(&server).get("/start").await.ok()["needs_setup"], false);
        server.stop(&world).await;
    });
}

/// Somebody whose browser is in a timezone.
fn browser(server: &Server, timezone: &str) -> Client {
    Client::with_headers(server, &[("x-timezone", timezone)])
}

#[test]
fn the_timezone_comes_from_the_browser_until_one_is_chosen() {
    run(async |world: World| {
        let account = world.agency().await.manager.account_id;
        world.user(account, "anna", &[]).await;
        let server = world.serve().await;
        // Names that no server knows, and browsers that say nothing.
        for unknown in ["Mars/Base", "Etc/Unknown", "", "x".repeat(5000).as_str()] {
            let current = browser(&server, unknown).log_in(&server, "anna").await;
            assert_eq!(current["preferences"]["timezone"], "UTC", "{unknown}");
        }
        let nobody = Client::login(&server, "anna").await;
        assert_eq!(timezone_of(&world, account).await, None);
        // Not logged in again yet, but looking at the preferences.
        let shown = async |client: &Client| {
            client.get("/preferences").await.ok()["values"]["timezone"].clone()
        };
        assert_eq!(shown(&nobody).await, "UTC");

        let stockholm = browser(&server, "Europe/Stockholm");
        let current = stockholm.log_in(&server, "anna").await;
        assert_eq!(current["preferences"]["timezone"], "Europe/Stockholm");
        assert_eq!(timezone_of(&world, account).await, Some(json!("Europe/Stockholm")));

        // On a journey, and a colleague somewhere else.
        world.user(account, "ben", &[]).await;
        for name in ["anna", "ben"] {
            let tokyo = browser(&server, "Asia/Tokyo");
            let current = tokyo.log_in(&server, name).await;
            assert_eq!(current["preferences"]["timezone"], "Europe/Stockholm", "{name}");
            assert_eq!(shown(&tokyo).await, "Europe/Stockholm");
        }
        server.stop(&world).await;
    });
}

#[test]
fn a_chosen_timezone_is_never_changed_not_even_utc() {
    run(async |world: World| {
        let account = world.agency().await.manager.account_id;
        world.user(account, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        // Something else is saved with what the page showed.
        client.put("/preferences", json!({ "week_start_day": 0 })).await.ok();
        assert_eq!(timezone_of(&world, account).await, None);
        client.put("/preferences", json!({ "timezone": "UTC" })).await.ok();
        let tokyo = browser(&server, "Asia/Tokyo");
        let current = tokyo.log_in(&server, "anna").await;
        assert_eq!(current["preferences"]["timezone"], "UTC");
        let shown = tokyo.get("/preferences").await.ok();
        assert_eq!(shown["values"]["timezone"], "UTC");
        server.stop(&world).await;
    });
}

#[test]
fn accounts_follow_the_timezone_above_them() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let (manager, buyer) = (agency.manager.account_id, agency.advertiser.account_id);
        world.user(manager, "anna", &[]).await;
        world.user(buyer, "adam", &[]).await;
        let server = world.serve().await;
        // An advertiser does not decide for the manager, nor for themselves.
        let current = browser(&server, "Asia/Tokyo").log_in(&server, "adam").await;
        assert_eq!(current["preferences"]["timezone"], "UTC");
        assert_eq!(account_preference::Entity::find().count(&world.db).await.unwrap(), 0);

        let root = browser(&server, "Europe/Stockholm");
        root.log_in(&server, "root").await;
        assert_eq!(timezone_of(&world, admin).await, Some(json!("Europe/Stockholm")));
        let anna = browser(&server, "Asia/Tokyo");
        let current = anna.log_in(&server, "anna").await;
        assert_eq!(current["preferences"]["timezone"], "Europe/Stockholm", "inherited");
        assert_eq!(timezone_of(&world, manager).await, None);
        let account = new_manager(&root).await;
        assert_eq!(timezone_of(&world, account).await, None, "inherited as well");
        server.stop(&world).await;
    });
}

/// Returns the account of a manager that was added.
async fn new_manager(client: &Client) -> i64 {
    let form = json!({
        "name": "East", "status": "active", "contact": "Eve", "email": "e@example.com",
        "logout_url": "",
    });
    let id = client.post("/managers", form).await.ok()["id"].as_i64().unwrap();
    let managers = client.get(&format!("/managers/{id}")).await.ok();
    managers["account_id"].as_i64().unwrap()
}

#[test]
fn a_new_manager_gets_the_timezone_if_nobody_has_one() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let server = world.serve().await;
        let quiet = Client::login(&server, "root").await;
        let account = new_manager(&quiet).await;
        assert_eq!(timezone_of(&world, account).await, None);
        // The same session, from a browser that says where it is.
        let root = browser(&server, "Asia/Tokyo");
        root.log_in(&server, "root").await;
        account_preference::Entity::delete_many().exec(&world.db).await.unwrap();
        let account = new_manager(&root).await;
        assert_eq!(timezone_of(&world, account).await, Some(json!("Asia/Tokyo")));
        server.stop(&world).await;
    });
}

#[test]
fn campaigns_that_have_dates_do_not_move() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let (dated, other) = (world.agency().await, world.agency().await);
        let manager = dated.manager.account_id;
        world.user(manager, "anna", &[]).await;
        world.user(other.manager.account_id, "ben", &[]).await;
        let mut row: campaign::ActiveModel = world.campaign(&dated, 5).await.into();
        row.ends_at = Set(Some("2027-01-31T23:59:59Z".parse().unwrap()));
        let campaign = row.update(&world.db).await.unwrap();
        world.campaign(&other, 5).await;
        let server = world.serve().await;
        let anna = browser(&server, "Asia/Tokyo");
        let current = anna.log_in(&server, "anna").await;
        assert_eq!(current["preferences"]["timezone"], "UTC", "as when the campaign was planned");
        // Neither from above.
        browser(&server, "Europe/Stockholm").log_in(&server, "root").await;
        assert_eq!(timezone_of(&world, admin).await, None);
        let shown = anna.get(&format!("/campaigns/{}", campaign.id)).await.ok();
        assert_eq!(shown["ends_on"], "2027-01-31");
        // Another account has nothing to lose.
        browser(&server, "Asia/Tokyo").log_in(&server, "ben").await;
        let theirs = timezone_of(&world, other.manager.account_id).await;
        assert_eq!(theirs, Some(json!("Asia/Tokyo")));
        // Once they have chosen, so has the administrator account.
        anna.put("/preferences", json!({ "timezone": "UTC" })).await.ok();
        browser(&server, "Europe/Stockholm").log_in(&server, "root").await;
        assert_eq!(timezone_of(&world, admin).await, Some(json!("Europe/Stockholm")));
        let shown = anna.get(&format!("/campaigns/{}", campaign.id)).await.ok();
        assert_eq!(shown["ends_on"], "2027-01-31");
        server.stop(&world).await;
    });
}

#[test]
fn half_a_login_does_not_choose_a_timezone() {
    run(async |world: World| {
        let account = world.agency().await.manager.account_id;
        world.user(account, "anna", &[]).await;
        let server = world.serve().await;
        let client = browser(&server, "Asia/Tokyo");
        // The password alone changes nothing.
        client.post("/session", password_of("anna")).await.ok();
        assert_eq!(timezone_of(&world, account).await, None);
        server.stop(&world).await;
    });
}

#[test]
fn the_sample_is_there_once_and_belongs_to_the_first_administrator() {
    run(async |world: World| {
        world.postpone_maintenance().await;
        let bucket = world.bucket().await;
        let mut options = None;
        let server = world.serve_with(|changed| {
            bucket.use_it(changed);
            options = Some(changed.clone());
        });
        let server = server.await;
        let (app, _task) = App::start(options.unwrap()).await.unwrap();
        // Two containers may start at the same time. Both find no sample before they wait for the
        // lock, so the second finds it only once it has the lock.
        let held = world.db.begin().await.unwrap();
        lock_administrators(&held).await.unwrap();
        let (first_one, second_one, ()) =
            tokio::join!(sample::create(&app), sample::create(&app), async {
                eventually(async || (waiting_for_locks(&world).await == 2).then_some(())).await;
                held.rollback().await.unwrap();
            });
        let website = first_one.unwrap();
        assert_eq!(second_one.unwrap(), website);
        assert_eq!(campaign::Entity::find().count(&world.db).await.unwrap(), 1);
        let banners = banner::Entity::find().all(&world.db).await.unwrap();
        assert!(banners.iter().all(|banner| !banner.iframe_friendly), "as images always are");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let router = sample::router(app.clone(), website);
        tokio::spawn(axum::serve(listener, router).into_future());
        let page = async || reqwest::get(&url).await.unwrap().text().await.unwrap();
        let zones = zone::Entity::find().order_by_asc(zone::Column::Id).all(&world.db).await;
        let zones = zones.unwrap();
        assert_eq!(zones.len(), 2);
        let shown = page().await;
        assert_eq!(shown.matches("/d/async.js").count(), 1, "one script for all zones: {shown}");
        for zone in &zones {
            assert!(shown.contains(&format!("data-reoxide-zoneid=\"{}\"", zone.id)), "{shown}");
            let path = format!("/d/frame?zoneid={}", zone.id);
            let ad = eventually(async || {
                let ad = server.get(&common::browser(), &path).await.text().await.unwrap();
                ad.contains("<img").then_some(ad)
            });
            let ad = ad.await;
            let (_, rest) = ad.split_once("http://localhost:").expect("from the bucket");
            let file = format!("http://localhost:{}", rest.split(['"', '\'']).next().unwrap());
            let file = reqwest::get(file).await.unwrap();
            assert_eq!(file.headers()["content-type"], "image/svg+xml");
        }

        // What is added later is there too, and names are no code.
        let added = zone::ActiveModel {
            website_id: Set(website),
            name: Set("<script>".into()),
            kind: Set(ZoneKind::VideoInline),
            ..Default::default()
        };
        added.insert(&world.db).await.unwrap();
        let shown = page().await;
        assert!(shown.contains("&lt;script&gt;") && shown.contains("/d/vast?zoneid="), "{shown}");

        let client = Client::new(&server);
        let path = format!("/setup/{}", code(&server).expect("a link in the log"));
        let half = client.post(&path, first("root")).await.ok();
        let current = client.second_half(&server, &half).await;
        assert_eq!(current["account"]["name"], "Default manager");
        let advertisers = client.get("/advertisers").await.ok();
        assert_eq!(advertisers[0]["name"], "Sample advertiser", "{advertisers}");
        let managers = manager::Entity::find().all(&world.db).await.unwrap();
        assert_eq!((managers.len(), managers[0].email.as_str()), (1, "root@example.com"));
        assert_eq!(client.get("/websites").await.ok()[0]["name"], "Sample website");

        // Deleted for good.
        let deleted = client.delete(&format!("/websites/{website}")).await;
        deleted.ok();
        assert_eq!(sample::create(&app).await.unwrap(), website);
        assert_eq!(client.get("/websites").await.ok(), json!([]));
        assert!(page().await.contains("No zones"));

        // Further administrators do not get the manager.
        create_admin(&world.db, "second", "second@example.com", PASSWORD.as_str()).await.unwrap();
        let links = account_user::Entity::find().count(&world.db).await.unwrap();
        assert_eq!(links, 3, "two for the first, one for the second");
        server.stop(&world).await;
    });
}
