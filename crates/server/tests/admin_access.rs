//! Logging in, and who may see and change what.

mod common;

use common::{Client, PASSWORD, World, app_code, browser, eventually, run, waiting_for_locks};
use redis::AsyncCommands;
use reoxide_entity::audit_log;
use reoxide_entity::enums::{AccountKind, AuditAction, Permission};
use reoxide_entity::{account, advertiser as advertisers, user, website, zone};
use reoxide_server::admin::passwords;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter, QueryOrder, SqlErr, TransactionTrait,
};
use serde_json::json;

fn advertiser(name: &str) -> serde_json::Value {
    json!({
        "name": name, "contact": "Someone", "email": "someone@example.com", "report": true,
        "report_interval": 7, "report_status_changes": true, "one_campaign_per_page": false,
        "comments": "",
    })
}

fn campaign(advertiser_id: i64) -> serde_json::Value {
    json!({
        "advertiser_id": advertiser_id, "name": "Summer", "priority": 0, "weight": 1,
        "revenue": "2.50", "revenue_type": "cpm", "total_cap": 0, "session_cap": 0,
        "block_seconds": 0, "show_capped_without_cookie": false, "companion": false,
        "anonymous": false, "comments": "",
    })
}

#[test]
fn nobody_has_to_be_named_unless_they_get_reports() {
    run(async |world: World| {
        let agency = world.agency().await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let anna = Client::login(&server, "anna").await;
        let manager = json!({
            "name": "North", "status": "active", "contact": "", "email": "", "logout_url": "",
        });
        let website = json!({
            "name": "News", "url": "https://news.example", "contact": "", "email": "",
            "comments": "",
        });
        let mut shop = advertiser("Shop");
        shop["contact"] = json!("");
        shop["email"] = json!("");
        shop["report"] = json!(false);
        shop["report_status_changes"] = json!(false);
        for (client, path, form) in [
            (&root, "/managers", manager),
            (&anna, "/websites", website),
            (&anna, "/advertisers", shop.clone()),
        ] {
            let id = client.post(path, form.clone()).await.ok()["id"].clone();
            let path = format!("{path}/{id}");
            assert_eq!(client.get(&path).await.ok()["email"], "");
            client.put(&path, form.clone()).await.ok();
            let mut wrong = form;
            wrong["email"] = json!("nobody");
            let problem = client.put(&path, wrong).await.fails(422);
            assert_eq!(problem["fields"], json!({ "email": "Not a valid email address" }));
        }
        for report in ["report", "report_status_changes"] {
            let mut form = shop.clone();
            form[report] = json!(true);
            let problem = anna.post("/advertisers", form.clone()).await.fails(422);
            assert_eq!(problem["fields"], json!({ "email": "Required" }), "{report}");
            let mut empty = form.clone();
            empty["name"] = json!("");
            let problem = anna.post("/advertisers", empty).await.fails(422);
            assert_eq!(problem["fields"].as_object().unwrap().len(), 2, "both at once: {problem}");
            form["email"] = json!("shop@example.com");
            let id = anna.post("/advertisers", form.clone()).await.ok()["id"].clone();
            form["email"] = json!("");
            anna.put(&format!("/advertisers/{id}"), form).await.fails(422);
        }
        server.stop(&world).await;
    });
}

#[test]
fn logging_in_and_out() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "Anna", &[]).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        client.get("/session").await.fails(401);
        client.get("/campaigns").await.fails(401);

        let wrong = json!({ "username": "anna", "password": "wrong" });
        let message = client.post("/session", wrong).await.fails(422);
        let nobody = json!({ "username": "nobody", "password": "wrong" });
        assert_eq!(client.post("/session", nobody).await.fails(422), message, "same answer");

        let login = json!({ "username": " ANNA ", "password": PASSWORD.as_str() });
        let address = format!("{}/api/session", server.url);
        let half = client.post("/session", login).await.ok();
        client.get("/session").await.fails(401);
        let key = client.post("/session/new-factor/app", json!({})).await.ok()["key"].clone();
        let code = json!({ "code": app_code(key.as_str().unwrap(), 0) });
        client.put("/session/new-factor/app", code).await.ok();
        assert_eq!((&half["username"], &half["is_new"]), (&json!("Anna"), &json!(true)));
        client.get("/session").await.fails(401);
        let finish = client.http.post(format!("{address}/new-factor")).json(&json!({}));
        let response = finish.send().await.unwrap();
        let cookies: Vec<_> = response.headers().get_all("set-cookie").iter().collect();
        let cookie = cookies[0].to_str().unwrap().to_owned();
        for attribute in ["reoxide_session=", "HttpOnly", "SameSite=Strict", "Path=/"] {
            assert!(cookie.contains(attribute), "{cookie}");
        }
        assert!(cookies[1].to_str().unwrap().starts_with("reoxide_login=;"), "the half is over");
        assert_eq!(response.headers()["cache-control"], "no-store");
        let current = client.get("/session").await.ok();
        assert_eq!(current["user"]["username"], "Anna");
        assert_eq!(current["account"]["kind"], "manager");
        assert!(!current.to_string().contains("argon2"), "the hash stays on the server");

        // Redis does not know the token itself.
        let token = cookie.split(['=', ';']).nth(1).unwrap().to_owned();
        let keys: Vec<String> = world.redis.clone().keys("session:*").await.unwrap();
        assert_eq!(keys.len(), 1);
        assert!(!keys[0].contains(&token));

        client.delete("/session").await.ok();
        client.get("/session").await.fails(401);
        let replayed =
            client.http.get(&address).header("cookie", format!("reoxide_session={token}"));
        client.send(replayed).await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn neighbouring_hosts_cannot_choose_the_session() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server =
            world.serve_with(|options| options.admin_url = Some("https://admin.example".into()));
        let server = server.await;
        let http = browser();
        let address = format!("{}/api/session", server.url);
        // Nobody sends cookies that are only for HTTPS to this server, so the test does.
        let cookie = std::cell::RefCell::new(String::new());
        let send = async |method: &str, path: &str, body: serde_json::Value| {
            let request = http.request(method.parse().unwrap(), format!("{address}{path}"));
            let request = request.header("host", "admin.example").header("x-requested-with", "x");
            let request = request.header("cookie", &*cookie.borrow()).json(&body);
            let response = request.send().await.unwrap();
            assert!(response.status().is_success(), "{path}: {}", response.status());
            if let Some(set) = response.headers().get("set-cookie") {
                let set = set.to_str().unwrap().to_owned();
                // Browsers refuse a cookie with this prefix from any other host, such as one with
                // ads.
                assert!(set.starts_with("__Host-reoxide_"), "{set}");
                for attribute in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/"] {
                    assert!(set.split("; ").any(|part| part == attribute), "{set}");
                }
                *cookie.borrow_mut() = set.split(';').next().unwrap().to_owned();
            }
            response.json::<serde_json::Value>().await.unwrap()
        };
        send("POST", "", json!({ "username": "anna", "password": PASSWORD.as_str() })).await;
        let key = send("POST", "/new-factor/app", json!({})).await["key"].clone();
        let code = json!({ "code": app_code(key.as_str().unwrap(), 0) });
        send("PUT", "/new-factor/app", code).await;
        send("POST", "/new-factor", json!({})).await;
        let cookie = cookie.into_inner();
        let token = cookie.strip_prefix("__Host-reoxide_session=").unwrap();
        let status = async |name: &str| {
            let request = http.get(&address).header("host", "admin.example");
            let request = request.header("cookie", format!("{name}={token}"));
            request.send().await.unwrap().status().as_u16()
        };
        assert_eq!(status("__Host-reoxide_session").await, 200);
        assert_eq!(status("reoxide_session").await, 401);
        server.stop(&world).await;
    });
}

#[test]
fn passwords_cannot_be_guessed_by_trying() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        let wrong = json!({ "username": "anna", "password": "wrong" });
        for _ in 0..10 {
            client.post("/session", wrong.clone()).await.fails(422);
        }
        let right = json!({ "username": "anna", "password": PASSWORD.as_str() });
        client.post("/session", right.clone()).await.fails(429);
        // Others do not lock the user out.
        let elsewhere = client.http.post(format!("{}/api/session", server.url));
        let elsewhere = elsewhere.header("x-forwarded-for", "203.0.113.9").json(&right);
        client.send(elsewhere).await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn limits_hold_for_whole_networks_and_always_end() {
    run(async |world: World| {
        let server = world.serve().await;
        let client = Client::new(&server);
        let ask = async |address: String| {
            let body = json!({ "email": "nobody@example.com" });
            let request = client.http.post(format!("{}/api/password-links", server.url));
            client.send(request.header("x-forwarded-for", address).json(&body)).await
        };
        // Everybody with IPv6 has more addresses than anybody can count.
        for host in 1..=10 {
            ask(format!("2001:db8:1:2::{host:x}")).await.ok();
        }
        ask("2001:db8:1:2:ffff::1".into()).await.fails(429);
        ask("2001:db8:1:3::1".into()).await.ok();

        // A server that stopped halfway must not lock anybody out for good.
        let mut redis = world.redis.clone();
        redis.set::<_, _, ()>("login:reset:192.0.2.1", 3).await.unwrap();
        ask("192.0.2.1".into()).await.ok();
        let left: i64 = redis.ttl("login:reset:192.0.2.1").await.unwrap();
        assert!(left > 0, "{left}");
        server.stop(&world).await;
    });
}

#[test]
fn an_office_behind_one_address_can_log_in_all_day() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        // One attempt is left for this address.
        world.redis.clone().set::<_, _, ()>("login:127.0.0.1", 49).await.unwrap();
        let right = json!({ "username": "anna", "password": PASSWORD.as_str() });
        for _ in 0..3 {
            client.post("/session", right.clone()).await.ok();
        }
        let wrong = json!({ "username": "somebody", "password": "wrong" });
        client.post("/session", wrong.clone()).await.fails(422);
        client.post("/session", wrong).await.fails(429);
        server.stop(&world).await;
    });
}

#[test]
fn other_websites_cannot_send_requests() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let cookies = reqwest::Client::new();
        let login = json!({ "username": "anna", "password": PASSWORD.as_str() });
        let response =
            cookies.post(format!("{}/api/session", server.url)).json(&login).send().await.unwrap();
        assert_eq!(response.status(), 403);
        let preflight = client
            .http
            .request(reqwest::Method::OPTIONS, format!("{}/api/session", server.url))
            .header("origin", "https://evil.example")
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "x-requested-with");
        let response = preflight.send().await.unwrap();
        assert!(response.headers().get("access-control-allow-origin").is_none());
        server.stop(&world).await;
    });
}

#[test]
fn accounts_are_separate() {
    run(async |world: World| {
        let (one, two) = (world.agency().await, world.agency().await);
        world.user(one.manager.account_id, "one", &[Permission::ManagerDelete]).await;
        world.user(two.manager.account_id, "two", &[Permission::ManagerDelete]).await;
        world.user(one.advertiser.account_id, "buyer", &[]).await;
        world.user(one.website.account_id, "site", &[]).await;
        let theirs = world.campaign(&one, 0).await;
        let server = world.serve().await;
        let others = [
            (Client::login(&server, "two").await, "two"),
            (Client::login(&server, "site").await, "site"),
        ];
        let advertiser_path = format!("/advertisers/{}", one.advertiser.id);
        let campaign_path = format!("/campaigns/{}", theirs.id);
        for (client, name) in &others {
            for (path, missing) in
                [(&advertiser_path, "/advertisers/999999"), (&campaign_path, "/campaigns/999999")]
            {
                // Nobody can tell the things of others from things that do not exist.
                let nothing = client.get(missing).await;
                assert!(matches!(nothing.status, 403 | 404), "{name} {path}");
                let found = client.get(path).await;
                assert_eq!(
                    (found.status, found.body),
                    (nothing.status, nothing.body),
                    "{name} {path}"
                );
                assert!(client.delete(path).await.status >= 400, "{name} {path}");
            }
            let change = client.put(&advertiser_path, advertiser("Mine")).await;
            assert!(change.status >= 400);
            let status = json!({ "ids": [theirs.id], "active": false });
            assert!(client.put("/campaigns/status", status).await.status >= 400);
            let added = client.post("/campaigns", campaign(one.advertiser.id)).await;
            assert!(added.status >= 400);
            let users = format!("/accounts/{}/users", one.advertiser.account_id);
            client.get(&users).await.fails(404);
        }
        others[0]
            .0
            .put(
                &format!("{campaign_path}/advertiser"),
                json!({
                    "advertiser_id": two.advertiser.id
                }),
            )
            .await
            .fails(404);

        // An advertiser sees its campaigns, but only the manager changes them.
        let buyer = Client::login(&server, "buyer").await;
        assert_eq!(buyer.get("/campaigns").await.ok().as_array().unwrap().len(), 1);
        buyer.get(&campaign_path).await.ok();
        buyer.delete(&campaign_path).await.fails(403);
        buyer
            .put("/campaigns/status", json!({ "ids": [theirs.id], "active": false }))
            .await
            .fails(403);
        buyer.get("/advertisers").await.fails(403);
        buyer.get("/managers").await.fails(403);
        buyer.get(&format!("/accounts/{}/users", one.advertiser.account_id)).await.fails(403);

        // Managers cannot move things into other accounts either.
        let one_client = Client::login(&server, "one").await;
        one_client
            .put(
                &format!("{campaign_path}/advertiser"),
                json!({
                    "advertiser_id": two.advertiser.id
                }),
            )
            .await
            .fails(404);
        one_client
            .put("/session/account", json!({ "account_id": two.manager.account_id }))
            .await
            .fails(404);
        one_client.get("/managers").await.fails(403);
        one_client.delete(&campaign_path).await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn administrators_work_as_any_account() {
    run(async |world: World| {
        let agency = world.agency().await;
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "root").await;
        client.get("/campaigns").await.fails(403);
        let accounts = client.get("/session/accounts").await.ok();
        assert_eq!(accounts.as_array().unwrap().len(), 4);
        let found = client.get("/session/accounts?query=ADVERT").await.ok();
        assert_eq!(found.as_array().unwrap().len(), 1);
        assert!(
            client.get("/session/accounts?query=%25").await.ok().as_array().unwrap().is_empty()
        );

        let switch = json!({ "account_id": agency.manager.account_id });
        let current = client.put("/session/account", switch).await.ok();
        assert_eq!(current["account"]["entity_id"], agency.manager.id);
        client.get("/campaigns").await.ok();
        // Starts there the next time.
        let again = Client::login(&server, "root").await;
        assert_eq!(again.get("/session").await.ok()["account"]["kind"], "manager");
        server.stop(&world).await;
    });
}

#[test]
fn managers_go_with_everything_that_belongs_to_them() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let (agency, other) = (world.agency().await, world.agency().await);
        world.zone(&agency).await;
        world.zone(&other).await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        world.user(agency.website.account_id, "ben", &[]).await;
        let both = world.user(agency.advertiser.account_id, "carol", &[]).await;
        world.link_user(both, other.advertiser.account_id, &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let anna = Client::login(&server, "anna").await;
        let form = |name: &str, status: &str| {
            json!({
                "name": name, "status": status, "contact": "Someone",
                "email": "someone@example.com", "logout_url": "",
            })
        };

        let path = format!("/managers/{}", agency.manager.id);
        anna.get("/managers").await.fails(403);
        anna.post("/managers", form("Mine", "active")).await.fails(403);
        anna.get(&path).await.fails(403);
        anna.put(&path, form("Mine", "active")).await.fails(403);
        anna.delete(&path).await.fails(403);

        let mut unsafe_link = form("North", "active");
        unsafe_link["logout_url"] = json!("javascript:alert(1)");
        let problem = root.post("/managers", unsafe_link).await.fails(422);
        assert!(problem["fields"]["logout_url"].is_string(), "{problem}");
        let mut nameless = form(" ", "active");
        nameless["email"] = json!("nobody");
        let problem = root.post("/managers", nameless).await.fails(422);
        let expected = json!({ "name": "Required", "email": "Not a valid email address" });
        assert_eq!(problem["fields"], expected);
        let north = root.post("/managers", form("North", "active")).await.ok();
        let shown = root.get(&format!("/managers/{}", north["id"])).await.ok();
        assert_eq!((&shown["name"], &shown["status"]), (&json!("North"), &json!("active")));

        root.put(&path, form("Renamed", "paused")).await.ok();
        let row = account::Entity::find_by_id(agency.manager.account_id).one(&world.db).await;
        assert_eq!(row.unwrap().unwrap().name, "Renamed", "the account has the same name");
        assert_eq!(root.get("/managers").await.ok().as_array().unwrap().len(), 3);

        root.delete(&path).await.ok();
        root.get(&path).await.fails(404);
        anna.get("/session").await.fails(401);
        let accounts = account::Entity::find().count(&world.db).await.unwrap();
        assert_eq!(accounts, 5, "the administrator, three of the other manager, and North");
        let sites = website::Entity::find().all(&world.db).await.unwrap();
        let buyers = advertisers::Entity::find().all(&world.db).await.unwrap();
        assert_eq!((sites.len(), sites[0].id), (1, other.website.id));
        assert_eq!((buyers.len(), buyers[0].id), (1, other.advertiser.id));
        assert_eq!(zone::Entity::find().count(&world.db).await.unwrap(), 1);
        let users = user::Entity::find().order_by_asc(user::Column::Id).all(&world.db).await;
        let names: Vec<_> = users.unwrap().into_iter().map(|user| user.username).collect();
        assert_eq!(names, ["root", "carol"], "only those with another account stay");
        Client::login(&server, "carol").await.get("/campaigns").await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn users_and_their_permissions() {
    run(async |world: World| {
        let agency = world.agency().await;
        let account = agency.website.account_id;
        world.user(agency.manager.account_id, "boss", &[]).await;
        world.user(account, "lead", &[Permission::SuperAccount, Permission::ZoneEdit]).await;
        let stranger = world.user(world.agency().await.manager.account_id, "stranger", &[]).await;
        let server = world.serve().await;
        let path = format!("/accounts/{account}/users");

        let boss = Client::login(&server, "boss").await;
        let new = |username: &str, permissions: &[&str]| {
            json!({
                "username": username, "name": "New", "email": "new@example.com",
                "permissions": permissions,
            })
        };
        let added = boss.post(&path, new("helper", &["zone_add", "manager_delete"])).await.ok();
        assert_eq!(added["is_new"], true);
        boss.post(&path, new("helper", &[])).await.fails(422);
        boss.post(&path, new("stranger", &[])).await.fails(422);
        boss.post(&path, new("x y", &[])).await.fails(422);
        let users = boss.get(&path).await.ok();
        let helper = &users["users"][0];
        assert_eq!(
            (&helper["username"], &helper["has_password"]),
            (&json!("helper"), &json!(false))
        );
        assert_eq!(helper["permissions"], json!(["zone_add"]), "only what fits a website");

        // Without an email server the link is shown to the one who created the user.
        let link = added["password_link"].as_str().unwrap();
        let token = link.rsplit('/').next().unwrap();
        let new_user = Client::new(&server);
        assert_eq!(new_user.get(&format!("/password-links/{token}")).await.ok()["is_new"], true);
        let short = json!({ "password": "short" });
        new_user.put(&format!("/password-links/{token}"), short).await.fails(422);
        let password = json!({ "password": "long enough now" });
        let link = new_user.put(&format!("/password-links/{token}"), password.clone()).await;
        new_user.second_half(&server, &link.ok()).await;
        assert_eq!(new_user.get("/session").await.ok()["account"]["id"], account);
        new_user.put(&format!("/password-links/{token}"), password).await.fails(409);
        new_user.get(&path).await.fails(403);

        // A user cannot give away permissions they do not have.
        let lead = Client::login(&server, "lead").await;
        let offered = lead.get(&path).await.ok()["grantable"].clone();
        assert_eq!(offered, json!(["zone_edit", "super_account"]));
        let id = added["id"].as_i64().unwrap();
        let wanted = json!({ "permissions": ["zone_edit", "zone_delete"] });
        lead.put(&format!("{path}/{id}"), wanted).await.ok();
        let users = lead.get(&path).await.ok();
        assert_eq!(users["users"][0]["permissions"], json!(["zone_add", "zone_edit"]));
        lead.put(&format!("{path}/{stranger}"), json!({ "permissions": [] })).await.fails(404);
        assert!(lead.get("/users?query=stranger").await.ok().as_array().unwrap().is_empty());

        // Users without any account are gone.
        boss.delete(&format!("{path}/{id}")).await.ok();
        assert!(user::Entity::find_by_id(id).one(&world.db).await.unwrap().is_none());
        new_user.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn the_last_administrator_stays() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        let root = world.user(admin, "root", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "root").await;
        let path = format!("/accounts/{admin}/users");
        client.delete(&format!("{path}/{root}")).await.fails(409);
        let second = json!({ "username": "second", "name": "Second", "email": "2@example.com" });
        client.post(&path, second).await.ok();
        client.delete(&format!("{path}/{root}")).await.ok();
        client.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn a_new_password_ends_other_sessions() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let (here, elsewhere) =
            (Client::login(&server, "anna").await, Client::login(&server, "anna").await);
        let wrong = json!({ "current_password": "wrong", "password": "another long one" });
        here.put("/me/password", wrong).await.fails(422);
        let right =
            json!({ "current_password": PASSWORD.as_str(), "password": "another long one" });
        here.put("/me/password", right).await.ok();
        here.get("/session").await.ok();
        elsewhere.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn another_tab_never_changes_the_wrong_account() {
    run(async |world: World| {
        let (first, second) = (world.agency().await, world.agency().await);
        let user = world.user(first.manager.account_id, "anna", &[]).await;
        world.link_user(user, second.manager.account_id, &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        // Two tabs share one session. Each says which account it shows.
        let add = async |account: i64| {
            let form = json!({
                "name": "Tab", "contact": "Tab", "email": "tab@example.com", "report": false,
                "report_interval": 7, "report_status_changes": false,
                "one_campaign_per_page": false, "comments": "",
            });
            let request = client.http.post(format!("{}/api/advertisers", server.url));
            client.send(request.header("x-account", account).json(&form)).await
        };
        add(first.manager.account_id).await.ok();
        let switch = json!({ "account_id": second.manager.account_id });
        client.put("/session/account", switch).await.ok();
        add(first.manager.account_id).await.fails(412);
        add(second.manager.account_id).await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn logging_out_leads_where_the_manager_wants() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        world.user(agency.website.account_id, "paper", &[]).await;
        let server = world.serve().await;
        for url in ["", "https://agency.example/bye"] {
            let mut row = agency.manager.clone().into_active_model();
            row.logout_url = Set(url.into());
            row.update(&world.db).await.unwrap();
            for name in ["anna", "paper"] {
                let client = Client::login(&server, name).await;
                let expected = if url.is_empty() { json!(null) } else { json!(url) };
                assert_eq!(client.delete("/session").await.ok()["url"], expected, "{name}");
                client.get("/campaigns").await.fails(401);
                client.delete("/session").await.ok();
            }
        }
        server.stop(&world).await;
    });
}

#[test]
fn links_end_with_the_password_or_address_they_were_made_for() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let account = agency.manager.account_id;
        let anna = world.user(account, "anna", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let link = async || {
            let path = format!("/accounts/{account}/users/{anna}/password-links");
            let link = root.post(&path, json!({})).await.ok()["password_link"].clone();
            let link = link.as_str().unwrap().to_owned();
            format!("/password-links/{}", link.rsplit('/').next().unwrap())
        };
        let (found_by_others, own) = (link().await, link().await);
        let somebody = Client::new(&server);
        somebody.get(&found_by_others).await.ok();
        let half = somebody.put(&own, json!({ "password": "my new password" })).await.ok();
        somebody.second_half(&server, &half).await;
        let theirs = json!({ "password": "their password" });
        somebody.get(&found_by_others).await.fails(409);
        somebody.put(&found_by_others, theirs.clone()).await.fails(409);

        let sent_to_old_address = link().await;
        let change = json!({ "email": "new@example.com", "current_password": "my new password" });
        somebody.put("/me/email", change).await.ok();
        somebody.put(&sent_to_old_address, theirs).await.fails(409);
        server.stop(&world).await;
    });
}

#[test]
fn names_cannot_add_lines_to_emails() {
    run(async |world: World| {
        let agency = world.agency().await;
        let id = world.user(agency.manager.account_id, "anna", &[]).await;
        let mut settings = reoxide_server::settings::Settings::default();
        settings.email.from_address = "ads@server.example".into();
        settings.save(&world.db).await.unwrap();
        let options = world.options("http://127.0.0.1").await;
        let (mut app, _task) = reoxide_server::app::App::start(options).await.unwrap();
        let mailer = reoxide_server::mail::Mailer::stub("http://127.0.0.1");
        std::sync::Arc::get_mut(&mut app).unwrap().mailer = mailer.clone();
        let user = user::Entity::find_by_id(id).one(&world.db).await.unwrap().unwrap();
        let user = user::Model { name: "Anna,\n\nyour bank has moved".into(), ..user };
        let link = passwords::send_link(&app, &user, passwords::Reason::Forgotten).await.unwrap();
        assert_eq!(link, None, "it was sent");
        let sent = mailer.sent().await;
        assert!(sent[0].1.contains("Dear Anna, your bank has moved,"), "{}", sent[0].1);
    });
}

#[test]
fn two_users_cannot_share_a_name() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        // As it happens if two people add a user at the same moment.
        let row = user::ActiveModel {
            username: Set("Anna".into()),
            name: Set("Anna".into()),
            email: Set("anna@example.com".into()),
            ..Default::default()
        };
        let error = row.insert(&world.db).await.unwrap_err();
        assert!(matches!(error.sql_err(), Some(SqlErr::UniqueConstraintViolation(_))), "{error}");
    });
}

#[test]
fn every_problem_of_a_form_is_named() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let mut form = campaign(agency.advertiser.id);
        form["total_cap"] = json!(-1);
        let problem = client.post("/campaigns", form).await.fails(422);
        assert_eq!(problem["fields"], json!({ "total_cap": "Must be at least 0" }));
        server.stop(&world).await;
    });
}

#[test]
fn changes_are_recorded() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[Permission::ManagerDelete]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let id = client.post("/advertisers", advertiser("Shop")).await.ok()["id"].clone();
        let path = format!("/advertisers/{id}");
        client.put(&path, advertiser("Shop")).await.ok();
        client.put(&path, advertiser("Better shop")).await.ok();
        client.delete(&path).await.ok();
        client.get(&path).await.fails(404);

        let log = audit_log::Entity::find()
            .order_by_asc(audit_log::Column::Id)
            .all(&world.db)
            .await
            .unwrap();
        let actions: Vec<_> = log.iter().map(|entry| entry.action).collect();
        let expected = [AuditAction::Create, AuditAction::Update, AuditAction::Delete];
        assert_eq!(actions, expected, "saving without a change is no change");
        assert_eq!(log[1].details["name"], "Better shop");
        let changed = json!({ "name": { "from": "Shop", "to": "Better shop" } });
        assert_eq!(log[1].details["fields"], changed);
        assert_eq!(log[1].account_id, agency.manager.account_id);
        assert_eq!(log[1].username, "anna");
        let accounts = account::Entity::find().all(&world.db).await.unwrap();
        assert_eq!(accounts.len(), 3, "the account of the advertiser is gone");
        server.stop(&world).await;
    });
}

#[test]
fn campaigns_are_created_changed_and_copied() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let mut form = campaign(agency.advertiser.id);
        let id = client.post("/campaigns", form.clone()).await.ok()["id"].clone();
        let path = format!("/campaigns/{id}");
        let shown = client.get(&path).await.ok();
        assert_eq!((&shown["status"], &shown["revenue"]), (&json!("running"), &json!("2.5")));

        form["weight"] = json!(0);
        let shown = client.put(&path, form.clone()).await.ok();
        assert_eq!(shown["status"], "inactive");
        assert_eq!(shown["inactive_reasons"], json!(["no_weight"]));
        form["weight"] = json!(2);
        form["starts_on"] = json!("2020-01-01");
        form["ends_on"] = json!("2019-12-31");
        let problem = client.put(&path, form.clone()).await.fails(422);
        assert!(problem["fields"]["ends_on"].is_string());
        form["ends_on"] = json!("2020-01-31");
        assert_eq!(client.put(&path, form.clone()).await.ok()["status"], "expired");
        form["ends_on"] = json!(null);
        let shown = client.put(&path, form.clone()).await.ok();
        assert_eq!(
            (&shown["status"], &shown["starts_on"]),
            (&json!("running"), &json!("2020-01-01"))
        );

        let pause = json!({ "ids": [id], "active": false });
        client.put("/campaigns/status", pause).await.ok();
        assert_eq!(client.put(&path, form).await.ok()["status"], "paused", "until activated");
        let copy = client.post(&format!("{path}/copies"), json!({})).await.ok()["id"].clone();
        let copy = client.get(&format!("/campaigns/{copy}")).await.ok();
        assert_eq!((&copy["name"], &copy["weight"]), (&json!("Copy of Summer"), &json!(2)));
        client.delete(&path).await.fails(403);
        server.stop(&world).await;
    });
}

#[test]
fn a_paused_campaign_waits_for_somebody_to_activate_it() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let mut form = campaign(agency.advertiser.id);
        let id = client.post("/campaigns", form.clone()).await.ok()["id"].clone();
        let path = format!("/campaigns/{id}");
        let switch = async |active: bool| {
            let change = json!({ "ids": [id], "active": active });
            client.put("/campaigns/status", change).await.ok();
            client.get(&path).await.ok()["status"].clone()
        };
        assert_eq!(switch(false).await, "paused");
        form["starts_on"] = json!("2020-01-01");
        form["ends_on"] = json!("2020-01-31");
        let shown = client.put(&path, form.clone()).await.ok();
        assert_eq!(shown["status"], "paused");
        assert_eq!(shown["inactive_reasons"], json!(["ended"]));
        // Moving the end must not start what somebody has stopped.
        form["ends_on"] = json!(null);
        assert_eq!(client.put(&path, form.clone()).await.ok()["status"], "paused");

        form["ends_on"] = json!("2020-01-31");
        client.put(&path, form.clone()).await.ok();
        assert_eq!(switch(true).await, "expired", "there is nothing left to run");
        form["ends_on"] = json!(null);
        assert_eq!(client.put(&path, form).await.ok()["status"], "running");
        server.stop(&world).await;
    });
}

#[test]
fn competing_by_ecpm_needs_a_price() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let contract = async |change: serde_json::Value| {
            let mut form = campaign(agency.advertiser.id);
            form["priority"] = json!(7);
            form["weight"] = json!(0);
            form["daily_target"] = json!({ "action": "impressions", "count": 100 });
            form.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            client.post("/campaigns", form).await.ok()["id"].clone()
        };
        let priced = contract(json!({})).await;
        let free = contract(json!({ "revenue": null })).await;
        let paused = contract(json!({ "revenue": null })).await;
        let pause = json!({ "ids": [paused], "active": false });
        client.put("/campaigns/status", pause).await.ok();
        let statuses = async || {
            let mut found = Vec::new();
            for id in [&priced, &free, &paused] {
                let shown = client.get(&format!("/campaigns/{id}")).await.ok();
                found.push(shown["status"].as_str().unwrap().to_owned());
            }
            found
        };
        assert_eq!(statuses().await, ["running", "running", "paused"]);
        client.put("/preferences", json!({ "contract_ecpm_enabled": true })).await.ok();
        assert_eq!(statuses().await, ["running", "inactive", "paused"]);
        client.put("/preferences", json!({ "contract_ecpm_enabled": false })).await.ok();
        assert_eq!(statuses().await, ["running", "running", "paused"]);
        let log = client.get("/audit").await.ok().to_string();
        assert!(log.contains("\"to\":\"inactive\""), "{log}");
        server.stop(&world).await;
    });
}

#[test]
fn users_choose_among_their_own_accounts_and_name_themselves() {
    run(async |world: World| {
        let (first, second) = (world.agency().await, world.agency().await);
        world.agency().await;
        let anna = world.user(first.manager.account_id, "anna", &[]).await;
        world.link_user(anna, second.manager.account_id, &[]).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let accounts = client.get("/session/accounts").await.ok();
        let mut ids: Vec<i64> =
            accounts.as_array().unwrap().iter().map(|row| row["id"].as_i64().unwrap()).collect();
        ids.sort_unstable();
        assert_eq!(ids, [first.manager.account_id, second.manager.account_id]);
        assert_eq!(client.get("/session/accounts?query=nothing").await.ok(), json!([]));

        client.put("/me/name", json!({ "name": "  Anna Svensson " })).await.ok();
        assert_eq!(client.get("/session").await.ok()["user"]["name"], "Anna Svensson");
        let problem = client.put("/me/name", json!({ "name": "" })).await.fails(422);
        assert_eq!(problem["fields"], json!({ "name": "Required" }));

        // Who lost the account they worked in last starts in another one.
        let switch = json!({ "account_id": second.manager.account_id });
        client.put("/session/account", switch).await.ok();
        use reoxide_entity::account_user;
        let link = account_user::Entity::delete_many()
            .filter(account_user::Column::UserId.eq(anna))
            .filter(account_user::Column::AccountId.eq(second.manager.account_id));
        assert_eq!(link.exec(&world.db).await.unwrap().rows_affected, 1);
        let again = Client::login(&server, "anna").await;
        assert_eq!(again.get("/session").await.ok()["account"]["id"], first.manager.account_id);

        let row = user::Entity::find_by_id(anna).one(&world.db).await.unwrap().unwrap();
        let mut row = row.into_active_model();
        row.active = Set(false);
        row.update(&world.db).await.unwrap();
        again.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn users_who_are_turned_off_cannot_finish_a_login_or_set_a_password() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let account = agency.manager.account_id;
        let anna = world.user(account, "anna", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let path = format!("/accounts/{account}/users/{anna}/password-links");
        let link = root.post(&path, json!({})).await.ok()["password_link"].clone();
        let link =
            format!("/password-links/{}", link.as_str().unwrap().rsplit('/').next().unwrap());
        let somebody = Client::new(&server);
        let long = json!({ "password": "x".repeat(1025) });
        let problem = somebody.put(&link, long).await.fails(422);
        assert_eq!(problem["fields"], json!({ "password": "Too long" }));
        let half = Client::new(&server);
        half.post("/session", common::password_of("anna")).await.ok();

        let row = user::Entity::find_by_id(anna).one(&world.db).await.unwrap().unwrap();
        let mut row = row.into_active_model();
        row.active = Set(false);
        row.update(&world.db).await.unwrap();
        somebody.put(&link, json!({ "password": "my new password" })).await.fails(403);
        half.post("/session/new-factor/app", json!({})).await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn too_many_passkey_logins_from_one_network_are_refused() {
    run(async |world: World| {
        let server = world.serve().await;
        let client = Client::new(&server);
        world.redis.clone().set::<_, _, ()>("login:passkey:127.0.0.1", 300).await.unwrap();
        client.post("/session/passkey", json!({})).await.fails(429);
        server.stop(&world).await;
    });
}

#[test]
fn forgotten_passwords_without_mail_are_logged() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.manager.account_id, "forgetful", &[]).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        let request = json!({ "email": "FORGETFUL@example.com" });
        client.post("/password-links", request).await.ok();
        let message = "no email could be sent to reset a password";
        eventually(async || common::LOG.lock().contains(message).then_some(())).await;
        server.stop(&world).await;
    });
}

/// A server whose emails a stub accepts, at the returned address.
async fn serve_with_mail(world: &World) -> (String, reoxide_server::mail::Mailer) {
    let mut settings = reoxide_server::settings::Settings::default();
    settings.email.from_address = "ads@server.example".into();
    settings.save(&world.db).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let options = world.options(&url).await;
    let (mut app, _writer) = reoxide_server::app::App::start(options).await.unwrap();
    let mailer = reoxide_server::mail::Mailer::stub(&url);
    std::sync::Arc::get_mut(&mut app).unwrap().mailer = mailer.clone();
    let router = reoxide_server::http::router(app);
    let service = router.into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await });
    (url, mailer)
}

/// Logs in on a server that the tests did not start, the first time for the user.
async fn first_login_at(url: &str, username: &str) -> reqwest::Client {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-requested-with", "test".parse().unwrap());
    let http = reqwest::Client::builder().cookie_store(true).default_headers(headers);
    let http = http.build().unwrap();
    let api = format!("{url}/api/session");
    let send = async |request: reqwest::RequestBuilder| {
        let response = request.send().await.unwrap();
        assert_eq!(response.status().as_u16() / 100, 2, "{}", response.url());
        response.json::<serde_json::Value>().await.unwrap_or_default()
    };
    send(http.post(&api).json(&common::password_of(username))).await;
    let app = send(http.post(format!("{api}/new-factor/app")).json(&json!({}))).await;
    let code = json!({ "code": app_code(app["key"].as_str().unwrap(), 0) });
    send(http.put(format!("{api}/new-factor/app")).json(&code)).await;
    send(http.post(format!("{api}/new-factor")).json(&json!({}))).await;
    http
}

#[test]
fn password_links_go_by_mail_when_mail_works() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let account = agency.manager.account_id;
        let anna = world.user(account, "anna", &[]).await;
        let (url, mailer) = serve_with_mail(&world).await;
        let root = first_login_at(&url, "root").await;
        let path = format!("{url}/api/accounts/{account}/users/{anna}/password-links");
        let sent = root.post(&path).json(&json!({})).send().await.unwrap();
        assert_eq!(sent.status(), 200);
        assert_eq!(
            sent.json::<serde_json::Value>().await.unwrap(),
            json!({ "password_link": null })
        );
        let mails = mailer.sent().await;
        assert_eq!(mails.len(), 1);
        assert_eq!(mails[0].0, ["anna@example.com"]);
        assert!(mails[0].1.contains("Somebody has asked to reset your"), "{}", mails[0].1);

        let forgotten = reqwest::Client::new().post(format!("{url}/api/password-links"));
        let forgotten = forgotten.header("x-requested-with", "test");
        let answer = forgotten.json(&json!({ "email": "anna@example.com" })).send().await;
        assert_eq!(answer.unwrap().status(), 204);
        let mails = eventually(async || {
            let mails = mailer.sent().await;
            (mails.len() == 2).then_some(mails)
        })
        .await;
        assert_eq!(mails[1].0, ["anna@example.com"]);
    });
}

#[test]
fn administrators_log_out_and_cannot_switch_to_accounts_that_do_not_exist() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        root.put("/session/account", json!({ "account_id": 0 })).await.fails(404);
        assert_eq!(root.delete("/session").await.ok(), json!({ "url": null }));
        server.stop(&world).await;
    });
}

#[test]
fn advertisers_and_websites_change_their_own_preferences() {
    run(async |world: World| {
        let agency = world.agency().await;
        world.user(agency.advertiser.account_id, "buyer", &[]).await;
        world.user(agency.website.account_id, "paper", &[]).await;
        let server = world.serve().await;
        for name in ["buyer", "paper"] {
            let client = Client::login(&server, name).await;
            let shown = client.put("/preferences", json!({ "hide_inactive": true })).await.ok();
            assert_eq!(shown["values"]["hide_inactive"], true, "{name}");
        }
        let log = audit_log::Entity::find().order_by_asc(audit_log::Column::Id);
        let log = log.all(&world.db).await.unwrap();
        let owners: Vec<_> = log
            .iter()
            .map(|row| (row.context.as_str(), row.advertiser_account_id, row.website_account_id))
            .collect();
        let (buyer, paper) = (agency.advertiser.account_id, agency.website.account_id);
        assert_eq!(
            owners,
            [("preferences", Some(buyer), None), ("preferences", None, Some(paper))]
        );
        server.stop(&world).await;
    });
}

#[test]
fn users_are_added_to_an_account_once() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let other = world.agency().await;
        let account = agency.manager.account_id;
        let anna = world.user(account, "anna", &[Permission::SuperAccount]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let add = async |client: &Client, account: i64, username: &str| {
            let path = format!("/accounts/{account}/users");
            client.post(&path, json!({ "username": username, "permissions": [] })).await
        };
        let problem = add(&root, agency.manager.account_id, "ANNA").await.fails(422);
        assert_eq!(problem["fields"], json!({ "username": "This user already has access" }));
        let third = world.agency().await;
        let added = add(&root, third.manager.account_id, "anna").await.ok();
        assert_eq!(added, json!({ "id": anna, "is_new": false, "password_link": null }));

        let client = Client::login(&server, "anna").await;
        let theirs = other.manager.account_id;
        client.get(&format!("/accounts/{theirs}/users")).await.fails(404);
        let path = format!("/accounts/{}/users", agency.manager.account_id);
        let new = json!({ "username": "newbie", "name": "Newbie", "email": "newbie@example.com" });
        let added = client.post(&path, new).await.ok();
        assert_eq!(added["is_new"], true);
        assert!(added["password_link"].as_str().unwrap().contains("/password/"), "{added}");
        // Without mail, only administrators get links for users that may be elsewhere too.
        let newbie = added["id"].as_i64().unwrap();
        let link = format!("{path}/{newbie}/password-links");
        let problem = client.post(&link, json!({})).await.fails(409);
        assert_eq!(problem["message"], "The email could not be sent");
        server.stop(&world).await;
    });
}

#[test]
fn a_user_added_to_an_account_that_is_being_deleted_finds_nothing() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let (agency, other) = (world.agency().await, world.agency().await);
        world.user(agency.manager.account_id, "anna", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        // Somebody deletes the other manager, and is not done yet when anna is added there.
        let account = other.manager.account_id;
        let deleting = world.db.begin().await.unwrap();
        account::Entity::delete_by_id(account).exec(&deleting).await.unwrap();
        let path = format!("/accounts/{account}/users");
        let adding = root.post(&path, json!({ "username": "anna", "permissions": [] }));
        let deleted = async {
            eventually(async || (waiting_for_locks(&world).await == 1).then_some(())).await;
            deleting.commit().await.unwrap();
        };
        let (added, ()) = tokio::join!(adding, deleted);
        added.fails(404);
        let anna = user::Entity::find().filter(user::Column::Username.eq("anna"));
        assert!(anna.one(&world.db).await.unwrap().is_some(), "she keeps her other account");
        server.stop(&world).await;
    });
}

#[test]
fn the_first_administrator_gives_a_manager_without_an_address_theirs() {
    run(async |world: World| {
        use reoxide_server::admin::accounts::{Administrator, add_administrator};
        let agency = world.agency().await;
        let hash = passwords::hash(PASSWORD.as_str()).await.unwrap();
        let first =
            Administrator { username: "root", email: "root@example.com", password_hash: hash };
        let (user, _) = add_administrator(&world.db, first).await.unwrap();
        assert_eq!(user.default_account_id, Some(agency.manager.account_id));
        let manager = reoxide_entity::manager::Entity::find_by_id(agency.manager.id);
        let manager = manager.one(&world.db).await.unwrap().unwrap();
        assert_eq!(manager.email, "root@example.com");
    });
}

#[test]
fn the_first_setup_says_which_service_does_not_answer() {
    run(async |world: World| {
        // Takes connections and never says a word.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = silent.local_addr().unwrap();
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((connection, _)) = silent.accept().await {
                open.push(connection);
            }
        });
        let bucket = world.bucket().await;
        let server = world.serve_with(|options| {
            bucket.use_it(options);
            options.storage.s3_endpoint = Some(format!("http://{address}"));
        });
        let server = server.await;
        let link = format!("{}/setup/", server.url);
        let code: String = {
            let log = common::LOG.lock();
            let (_, rest) = log.split_once(&link).unwrap();
            rest.chars().take_while(char::is_ascii_hexdigit).collect()
        };
        let check = Client::new(&server).get(&format!("/setup/{code}")).await.ok();
        let problems = (&check["postgres"], &check["redis"], &check["storage"]);
        assert_eq!(problems, (&json!(null), &json!(null), &json!("No answer")));
        server.stop(&world).await;
    });
}

#[test]
fn the_first_administrator_leaves_the_address_of_a_manager_that_has_one() {
    run(async |world: World| {
        use reoxide_server::admin::accounts::{Administrator, add_administrator};
        let agency = world.agency().await;
        let mut manager = agency.manager.clone().into_active_model();
        manager.email = Set("boss@example.com".into());
        manager.update(&world.db).await.unwrap();
        let hash = passwords::hash(PASSWORD.as_str()).await.unwrap();
        let first =
            Administrator { username: "root", email: "root@example.com", password_hash: hash };
        add_administrator(&world.db, first).await.unwrap();
        let manager = reoxide_entity::manager::Entity::find_by_id(agency.manager.id);
        let manager = manager.one(&world.db).await.unwrap().unwrap();
        assert_eq!(manager.email, "boss@example.com");
    });
}

#[test]
fn what_has_gone_meanwhile_is_not_found() {
    run(async |world: World| {
        use reoxide_server::admin::error::Error;
        // As it happens if somebody deletes a zone while another links it.
        let row = reoxide_entity::campaign_zone::ActiveModel {
            campaign_id: Set(i64::MAX),
            zone_id: Set(i64::MAX),
        };
        let error = row.insert(&world.db).await.unwrap_err();
        let error = Error::from(error);
        assert!(matches!(error, Error::NotFound), "{error:?}");
    });
}
