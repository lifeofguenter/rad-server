//! Nobody works in the admin without a second factor, whatever they try.

mod common;

use common::{
    Answer, Client, PASSWORD, Server, World, app_code, app_code_at, app_step, eventually,
    password_of, run, waiting_for_locks,
};
use redis::AsyncCommands;
use reoxide_entity::enums::AccountKind;
use reoxide_entity::{audit_log, authenticator_app, passkey, recovery_code, setting, user};
use reoxide_server::admin::accounts::reset_second_factor_of;
use reoxide_server::admin::factors;
use reoxide_server::admin::passwords::{self, digest};
use sea_orm::ActiveValue::{Set, Unchanged};
use sea_orm::{
    ConnectionTrait, DatabaseTransaction, DbBackend, EntityTrait, PaginatorTrait, QueryOrder,
    QuerySelect, Statement, TransactionTrait,
};
use serde_json::{Value, json};
use url::Url;
use webauthn_authenticator_rs::WebauthnAuthenticator;
use webauthn_authenticator_rs::softpasskey::SoftPasskey;

/// A server whose admin has a host name, as passkeys need one.
async fn serve(world: &World) -> Server {
    let named = |options: &mut reoxide_server::options::Options| {
        options.delivery_url = options.delivery_url.replace("127.0.0.1", "localhost");
    };
    world.serve_with(named).await
}

/// An authenticator that asks for a fingerprint, or claims to have done so.
struct Device {
    authenticator: SoftPasskey,
    origin: Url,
    /// What it remembers about its only passkey.
    id: Value,
    handle: Value,
}

impl Device {
    fn new() -> Self {
        let origin = Url::parse("http://localhost").unwrap();
        let authenticator = SoftPasskey::new(true);
        Self { authenticator, origin, id: Value::Null, handle: Value::Null }
    }

    fn create(&mut self, mut options: Value) -> Value {
        let wanted = &mut options["publicKey"];
        let selection = &mut wanted["authenticatorSelection"];
        assert_eq!(selection["residentKey"], "required", "or it needs a username later");
        assert_eq!(selection["userVerification"], "required");
        // This one always remembers, but says that it cannot.
        selection["requireResidentKey"] = json!(false);
        self.handle = wanted["user"]["id"].clone();
        let options = serde_json::from_value(options).unwrap();
        let made = self.authenticator.do_registration(self.origin.clone(), options).unwrap();
        let made = serde_json::to_value(made).unwrap();
        self.id = made["rawId"].clone();
        made
    }

    fn answer(&mut self, mut options: Value) -> Value {
        assert_eq!(options["publicKey"]["userVerification"], "required");
        options["publicKey"]["allowCredentials"] = json!([{ "type": "public-key", "id": self.id }]);
        self.sign(options)
    }

    fn sign(&mut self, options: Value) -> Value {
        let options = serde_json::from_value(options).unwrap();
        let signed = self.authenticator.do_authentication(self.origin.clone(), options).unwrap();
        let mut signed = serde_json::to_value(signed).unwrap();
        signed["response"]["userHandle"] = self.handle.clone();
        signed
    }
}

/// Logs in for the first time with a new passkey. Returns the recovery codes.
async fn first_login(client: &Client, device: &mut Device, username: &str) -> Vec<String> {
    let half = client.post("/session", password_of(username)).await.ok();
    assert_eq!((&half["is_new"], &half["passkey_host"]), (&json!(true), &json!("localhost")));
    let options = client.post("/session/new-factor/passkey", json!({})).await.ok();
    let credential = device.create(options);
    let new = json!({ "name": "Laptop", "credential": credential });
    let codes = client.put("/session/new-factor/passkey", new).await.ok();
    client.post("/session/new-factor", json!({})).await.ok();
    serde_json::from_value(codes["codes"].clone()).unwrap()
}

async fn passkey_login(client: &Client, device: &mut Device) -> Answer {
    let options = client.post("/session/passkey", json!({})).await.ok();
    assert!(options["publicKey"]["allowCredentials"].as_array().is_none_or(Vec::is_empty));
    let credential = device.answer(options);
    client.put("/session/passkey", json!({ "credential": credential })).await
}

async fn anna(world: &World) -> i64 {
    let agency = world.agency().await;
    world.user(agency.manager.account_id, "anna", &[]).await
}

#[test]
fn a_passkey_is_a_whole_login() {
    run(async |world: World| {
        let id = anna(&world).await;
        let server = serve(&world).await;
        let start = json!({ "needs_setup": true, "passkey_host": "localhost" });
        assert_eq!(Client::new(&server).get("/start").await.ok(), start);
        let mut device = Device::new();
        let codes = first_login(&Client::new(&server), &mut device, "anna").await;
        assert_eq!(codes.len(), 10);

        let client = Client::new(&server);
        let current = passkey_login(&client, &mut device).await.ok();
        assert_eq!(current["user"]["id"], id);
        client.get("/campaigns").await.ok();
        let row = passkey::Entity::find().one(&world.db).await.unwrap().unwrap();
        assert_eq!((row.name.as_str(), row.last_used_at.is_some()), ("Laptop", true));

        // The same answer does not work a second time, not even with the cookie it was made for.
        let client = Client::new(&server);
        let options = client.post("/session/passkey", json!({})).await.ok();
        let login = json!({ "credential": device.answer(options) });
        client.put("/session/passkey", login.clone()).await.ok();
        client.delete("/session").await.ok();
        client.put("/session/passkey", login.clone()).await.fails(401);
        client.post("/session/passkey", json!({})).await.ok();
        client.put("/session/passkey", login).await.fails(409);
        client.get("/session").await.fails(401);

        // Somebody who may not log in any more cannot do so with a passkey either.
        let locked = user::ActiveModel {
            id: sea_orm::ActiveValue::Unchanged(id),
            active: sea_orm::ActiveValue::Set(false),
            ..Default::default()
        };
        user::Entity::update(locked).exec(&world.db).await.unwrap();
        passkey_login(&client, &mut device).await.fails(409);
        server.stop(&world).await;
    });
}

#[test]
fn an_answer_that_was_overheard_is_worthless() {
    run(async |world: World| {
        anna(&world).await;
        let server = serve(&world).await;
        let mut device = Device::new();
        first_login(&Client::new(&server), &mut device, "anna").await;
        // Somebody sends exactly what the browser has sent, with its cookie.
        let http = common::browser();
        let address = format!("{}/api/session/passkey", server.url);
        let ask = http.post(&address).header("x-requested-with", "x").json(&json!({}));
        let asked = ask.send().await.unwrap();
        let cookie = asked.headers()["set-cookie"].to_str().unwrap().to_owned();
        let cookie = cookie.split(';').next().unwrap().to_owned();
        let answer = json!({ "credential": device.answer(asked.json().await.unwrap()) });
        let send = async || {
            let request = http.put(&address).header("x-requested-with", "x");
            let request = request.header("cookie", &cookie).json(&answer);
            request.send().await.unwrap().status().as_u16()
        };
        let (one, two) = tokio::join!(send(), send());
        let mut statuses = [one, two];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 409]);
        assert_eq!(send().await, 409);
        server.stop(&world).await;
    });
}

#[test]
fn forged_passkeys_are_refused() {
    run(async |world: World| {
        anna(&world).await;
        let other = world.agency().await.manager.account_id;
        world.user(other, "ben", &[]).await;
        let server = serve(&world).await;
        let mut device = Device::new();
        first_login(&Client::new(&server), &mut device, "anna").await;
        let mut other_device = Device::new();
        first_login(&Client::new(&server), &mut other_device, "ben").await;
        let client = Client::new(&server);
        let attempt = async |change: &dyn Fn(&mut Value), device: &mut Device| {
            let options = client.post("/session/passkey", json!({})).await.ok();
            let mut credential = device.answer(options);
            change(&mut credential);
            client.put("/session/passkey", json!({ "credential": credential })).await
        };
        attempt(&|_| (), &mut device).await.ok();
        client.delete("/session").await.ok();

        // The signature of one, with the name of another.
        let theirs = other_device.handle.clone();
        let claim = |credential: &mut Value| credential["response"]["userHandle"] = theirs.clone();
        attempt(&claim, &mut device).await.fails(409);
        let nobody = |credential: &mut Value| credential["response"]["userHandle"] = Value::Null;
        attempt(&nobody, &mut device).await.fails(409);
        let (id, handle) = (other_device.id.clone(), other_device.handle.clone());
        let swap = |credential: &mut Value| {
            credential["rawId"] = id.clone();
            credential["id"] = id.clone();
            credential["response"]["userHandle"] = handle.clone();
        };
        attempt(&swap, &mut device).await.fails(409);
        let flip = |credential: &mut Value| {
            let signature = credential["response"]["signature"].as_str().unwrap();
            // Not at the very end, where not every letter is valid.
            let at = signature.len() - 12;
            let other = if &signature[at..=at] == "A" { "B" } else { "A" };
            let forged = format!("{}{other}{}", &signature[..at], &signature[at + 1..]);
            credential["response"]["signature"] = json!(forged);
        };
        attempt(&flip, &mut device).await.fails(409);

        // Another website that looks like this one.
        device.origin = Url::parse("https://localhost.evil.example").unwrap();
        let options = client.post("/session/passkey", json!({})).await.ok();
        let mut for_them = options.clone();
        for_them["publicKey"]["rpId"] = json!("localhost.evil.example");
        let credential = device.answer(for_them);
        client.put("/session/passkey", json!({ "credential": credential })).await.fails(409);
        device.origin = Url::parse("http://localhost").unwrap();

        // Somebody who has found the device, but not unlocked it.
        let mut options = client.post("/session/passkey", json!({})).await.ok();
        options["publicKey"]["userVerification"] = json!("discouraged");
        options["publicKey"]["allowCredentials"] =
            json!([{ "type": "public-key", "id": device.id }]);
        let credential = device.sign(options);
        client.put("/session/passkey", json!({ "credential": credential })).await.fails(409);

        // An answer to a question of somebody else, and one that comes too late.
        let options = Client::new(&server).post("/session/passkey", json!({})).await.ok();
        client.post("/session/passkey", json!({})).await.ok();
        let credential = device.answer(options);
        client.put("/session/passkey", json!({ "credential": credential })).await.fails(409);
        let options = client.post("/session/passkey", json!({})).await.ok();
        let mut redis = world.redis.clone();
        let questions: Vec<String> = redis.keys("question:any:*").await.unwrap();
        for question in &questions {
            let left: i64 = redis.ttl(question).await.unwrap();
            assert!((1..=300).contains(&left), "{left}");
        }
        redis.del::<_, ()>(questions).await.unwrap();
        let credential = device.answer(options);
        client.put("/session/passkey", json!({ "credential": credential })).await.fails(409);
        client.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn a_password_needs_the_users_own_passkey() {
    run(async |world: World| {
        anna(&world).await;
        let other = world.agency().await.manager.account_id;
        world.user(other, "ben", &[]).await;
        let server = serve(&world).await;
        let (mut hers, mut his) = (Device::new(), Device::new());
        first_login(&Client::new(&server), &mut hers, "anna").await;
        first_login(&Client::new(&server), &mut his, "ben").await;

        let client = Client::new(&server);
        let half = client.post("/session", password_of("anna")).await.ok();
        let expected = json!({
            "username": "anna", "is_new": false, "has_passkey": true, "has_app": false,
            "passkey_host": "localhost",
        });
        assert_eq!(half, expected);
        let ask = async || client.post("/session/second-factor/passkey", json!({})).await.ok();
        let prove = async |credential: Value| {
            let proof = json!({ "kind": "passkey", "credential": credential });
            client.post("/session/second-factor", proof).await
        };
        let options = ask().await;
        assert_eq!(options["publicKey"]["allowCredentials"][0]["id"], hers.id);
        prove(his.answer(options)).await.fails(409);
        client.get("/session").await.fails(401);
        let answer = hers.answer(ask().await);
        prove(answer.clone()).await.ok();
        assert_eq!(client.get("/session").await.ok()["user"]["username"], "anna");
        prove(answer).await.fails(401);

        // A copy of the authenticator that has signed less often.
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let rows = passkey::Entity::find().order_by_asc(passkey::Column::Id);
        let row = rows.one(&world.db).await.unwrap().unwrap();
        let mut credential = row.credential.clone();
        credential["cred"]["counter"] = json!(1000);
        let mut newer: passkey::ActiveModel = row.into();
        newer.credential = sea_orm::ActiveValue::Set(credential);
        passkey::Entity::update(newer).exec(&world.db).await.unwrap();
        let options = client.post("/session/second-factor/passkey", json!({})).await.ok();
        let proof = json!({ "kind": "passkey", "credential": hers.answer(options) });
        client.post("/session/second-factor", proof).await.fails(409);
        server.stop(&world).await;
    });
}

async fn app_of(client: &Client) -> String {
    let app = client.post("/session/new-factor/app", json!({})).await.ok();
    let qr = app["qr"].as_str().unwrap();
    assert!(qr.contains("<svg"), "{qr}");
    app["key"].as_str().unwrap().to_owned()
}

fn code(key: &str, steps: i64) -> Value {
    json!({ "kind": "app", "code": app_code(key, steps) })
}

#[test]
fn a_code_of_the_app_works_once() {
    run(async |world: World| {
        anna(&world).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let key = app_of(&client).await;
        let wrong = json!({ "code": "000000x" });
        let problem = client.put("/session/new-factor/app", wrong).await.fails(422);
        assert_eq!(problem["fields"]["code"], "The code is wrong");
        // A typing mistake does not change the key.
        let now = app_step();
        let at = |step| json!({ "kind": "app", "code": app_code_at(&key, step) });
        let right = json!({ "code": app_code_at(&key, now) });
        client.put("/session/new-factor/app", right).await.ok();
        client.post("/session/new-factor", json!({})).await.ok();

        let half = async || {
            let client = Client::new(&server);
            client.post("/session", password_of("anna")).await.ok();
            client
        };
        let (one, two) = (half().await, half().await);
        one.post("/session/second-factor", at(now)).await.fails(422);
        for step in [now - 9, now + 9] {
            one.post("/session/second-factor", at(step)).await.fails(422);
        }
        // Two browsers send the same new code at once.
        let next = at(now + 1);
        let (first, second) = tokio::join!(
            one.post("/session/second-factor", next.clone()),
            two.post("/session/second-factor", next.clone()),
        );
        let mut statuses = [first.status, second.status];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 422], "a code is for one login");
        // Codes from before the last one are gone with it.
        let late = half().await;
        late.post("/session/second-factor", at(now)).await.fails(422);
        late.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn codes_cannot_be_guessed_from_many_addresses() {
    run(async |world: World| {
        let id = anna(&world).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let key = app_of(&client).await;
        let codes = json!({ "code": app_code(&key, 0) });
        let codes = client.put("/session/new-factor/app", codes).await.ok();
        let recovery = json!({ "kind": "recovery_code", "code": codes["codes"][0] });
        let guess = async |address: usize, proof: Value| {
            let from = format!("203.0.113.{address}");
            let client = Client::with_headers(&server, &[("x-forwarded-for", &from)]);
            client.post("/session", password_of("anna")).await.ok();
            client.post("/session/second-factor", proof).await.status
        };
        for address in 0..10 {
            let kind = if address % 2 == 0 { "app" } else { "recovery_code" };
            assert_eq!(guess(address, json!({ "kind": kind, "code": "123" })).await, 422);
        }
        assert_eq!(guess(20, code(&key, 1)).await, 429);
        assert_eq!(guess(21, recovery.clone()).await, 429);
        let left: i64 = world.redis.clone().ttl(format!("login:second-factor:{id}")).await.unwrap();
        assert!((1..=900).contains(&left), "{left}");
        world.redis.clone().del::<_, ()>(format!("login:second-factor:{id}")).await.unwrap();
        assert_eq!(guess(22, recovery).await, 200);
        server.stop(&world).await;
    });
}

#[test]
fn a_password_alone_opens_nothing() {
    run(async |world: World| {
        let id = anna(&world).await;
        let server = serve(&world).await;
        let somebody = Client::new(&server);
        let doors = [
            "/session/new-factor",
            "/session/new-factor/app",
            "/session/new-factor/passkey",
            "/session/second-factor/passkey",
        ];
        for path in doors {
            somebody.post(path, json!({})).await.fails(401);
        }
        somebody.post("/session", password_of("anna")).await.ok();
        for path in ["/session", "/campaigns", "/me/second-factor", "/session/accounts"] {
            somebody.get(path).await.fails(401);
        }
        somebody.put("/me/name", json!({ "name": "x" })).await.fails(401);
        // The codes come first.
        somebody.post("/session/new-factor", json!({})).await.fails(403);
        somebody
            .post("/session/second-factor", code("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", 0))
            .await
            .fails(422);
        // The half is no session under the name of one.
        let half: Vec<String> = world.redis.clone().keys("half-login:*").await.unwrap();
        assert_eq!(half.len(), 1);
        let token = {
            let http = common::browser();
            let request = http.post(format!("{}/api/session", server.url));
            let request = request.header("x-requested-with", "x").json(&password_of("anna"));
            let response = request.send().await.unwrap();
            let cookie = response.headers()["set-cookie"].to_str().unwrap().to_owned();
            assert!(cookie.starts_with("reoxide_login="), "{cookie}");
            cookie.split(['=', ';']).nth(1).unwrap().to_owned()
        };
        let claim = somebody.http.get(format!("{}/api/session", server.url));
        let claim = claim.header("cookie", format!("reoxide_session={token}"));
        somebody.send(claim).await.fails(401);

        // Whoever knows the password cannot add a factor to the one there is.
        let mut device = Device::new();
        let early = Client::new(&server);
        early.post("/session", password_of("anna")).await.ok();
        let key = app_of(&early).await;
        first_login(&Client::new(&server), &mut device, "anna").await;
        let confirm = json!({ "code": app_code(&key, 0) });
        early.put("/session/new-factor/app", confirm).await.fails(401);
        let late = Client::new(&server);
        assert_eq!(late.post("/session", password_of("anna")).await.ok()["is_new"], false);
        for path in &doors[..3] {
            late.post(path, json!({})).await.fails(403);
        }
        assert_eq!(authenticator_app::Entity::find().count(&world.db).await.unwrap(), 0);

        // Half a login ends soon, and with the password it was for.
        let mut redis = world.redis.clone();
        let halves: Vec<String> = redis.keys("half-login:*").await.unwrap();
        for half in &halves {
            let left: i64 = redis.ttl(half).await.unwrap();
            assert!((1..=900).contains(&left), "{left}");
        }
        redis.del::<_, ()>(halves).await.unwrap();
        late.post("/session/second-factor/passkey", json!({})).await.fails(401);
        late.post("/session", password_of("anna")).await.ok();
        let other = user::ActiveModel {
            id: sea_orm::ActiveValue::Unchanged(id),
            password_hash: sea_orm::ActiveValue::Set(Some("another".into())),
            ..Default::default()
        };
        user::Entity::update(other).exec(&world.db).await.unwrap();
        late.post("/session/second-factor/passkey", json!({})).await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn only_one_of_two_gets_to_set_up_the_first_factor() {
    run(async |world: World| {
        anna(&world).await;
        let server = world.serve().await;
        let (one, two) = (Client::new(&server), Client::new(&server));
        let mut confirm = Vec::new();
        for client in [&one, &two] {
            client.post("/session", password_of("anna")).await.ok();
            confirm.push(json!({ "code": app_code(&app_of(client).await, 0) }));
        }
        let (first, second) = tokio::join!(
            one.put("/session/new-factor/app", confirm[0].clone()),
            two.put("/session/new-factor/app", confirm[1].clone()),
        );
        let mut statuses = [first.status, second.status];
        statuses.sort_unstable();
        assert!(statuses == [200, 401] || statuses == [200, 403], "{statuses:?}");
        assert_eq!(recovery_code::Entity::find().count(&world.db).await.unwrap(), 10);
        server.stop(&world).await;
    });
}

/// Confirms anna's first app while somebody else has changed her and not saved yet.
async fn set_up_while(
    world: &World,
    server: &Server,
    id: i64,
    change: impl AsyncFnOnce(&DatabaseTransaction),
) -> Answer {
    let client = Client::new(server);
    client.post("/session", password_of("anna")).await.ok();
    let confirm = json!({ "code": app_code(&app_of(&client).await, 0) });
    let other = world.db.begin().await.unwrap();
    user::Entity::find_by_id(id).lock_exclusive().one(&other).await.unwrap();
    change(&other).await;
    let confirming = client.put("/session/new-factor/app", confirm);
    let saved = async {
        eventually(async || (waiting_for_locks(world).await == 1).then_some(())).await;
        other.commit().await.unwrap();
    };
    tokio::join!(confirming, saved).0
}

#[test]
fn a_change_of_the_user_in_the_meantime_ends_the_setup_of_the_first_factor() {
    run(async |world: World| {
        let id = anna(&world).await;
        world.postpone_maintenance().await;
        let server = world.serve().await;
        // Somebody sets her password again.
        let password = async |db: &DatabaseTransaction| {
            let hash = passwords::hash(PASSWORD.as_str()).await.unwrap();
            let row = user::ActiveModel {
                id: Unchanged(id),
                password_hash: Set(Some(hash)),
                ..Default::default()
            };
            user::Entity::update(row).exec(db).await.unwrap();
        };
        set_up_while(&world, &server, id, password).await.fails(401);
        // Somebody else who knows the password sets up an app first.
        let app = async |db: &DatabaseTransaction| {
            let row = authenticator_app::ActiveModel {
                user_id: Set(id),
                secret: Set(vec![0; 20]),
                last_step: Set(0),
                created_at: Set(chrono::Utc::now()),
            };
            authenticator_app::Entity::insert(row).exec_without_returning(db).await.unwrap();
        };
        set_up_while(&world, &server, id, app).await.fails(401);
        assert_eq!(recovery_code::Entity::find().count(&world.db).await.unwrap(), 0);
        server.stop(&world).await;
    });
}

#[test]
fn of_two_requests_that_finish_the_same_login_one_gets_the_session() {
    run(async |world: World| {
        let id = anna(&world).await;
        world.postpone_maintenance().await;
        let server = world.serve().await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let key = app_of(&client).await;
        let codes = client.put("/session/new-factor/app", json!({ "code": app_code(&key, 0) }));
        let codes = codes.await.ok();
        client.post("/session/new-factor", json!({})).await.ok();

        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        // The code of the app waits to be used up. Meanwhile a recovery code finishes the login.
        let holding = world.db.begin().await.unwrap();
        authenticator_app::Entity::find_by_id(id).lock_exclusive().one(&holding).await.unwrap();
        let by_app = client.post("/session/second-factor", code(&key, 1));
        let by_recovery = async {
            eventually(async || (waiting_for_locks(&world).await == 1).then_some(())).await;
            let recovery = json!({ "kind": "recovery_code", "code": codes["codes"][0] });
            let answer = client.post("/session/second-factor", recovery).await;
            holding.commit().await.unwrap();
            answer
        };
        let (by_app, by_recovery) = tokio::join!(by_app, by_recovery);
        by_recovery.ok();
        by_app.fails(401);
        client.get("/session").await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn a_name_too_long_for_a_qr_code_is_an_error() {
    run(async |world: World| {
        anna(&world).await;
        // Far longer than the settings take, as only a hand in the database can write it.
        let name = "x".repeat(3000);
        let interface = setting::ActiveModel {
            name: Set("interface".into()),
            value: Set(json!({ "application_name": name })),
        };
        setting::Entity::insert(interface).exec_without_returning(&world.db).await.unwrap();
        let server = world.serve().await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        client.post("/session/new-factor/app", json!({})).await.fails(500);
        assert!(common::LOG.lock().contains("no QR code: data too long"));
        server.stop(&world).await;
    });
}

#[test]
fn sessions_from_before_the_second_factor_are_over() {
    run(async |world: World| {
        let id = anna(&world).await;
        let server = world.serve().await;
        let row = user::Entity::find_by_id(id).one(&world.db).await.unwrap().unwrap();
        let password = digest(row.password_hash.as_deref().unwrap())[..16].to_owned();
        let account = row.default_account_id;
        let token = "ab".repeat(32);
        // As the previous version stored it.
        let stored = json!({ "user_id": id, "account_id": account, "password": password });
        let key = format!("session:{}", digest(&token));
        world.redis.clone().set::<_, _, ()>(key, stored.to_string()).await.unwrap();
        let client =
            Client::with_headers(&server, &[("cookie", &format!("reoxide_session={token}"))]);
        client.get("/session").await.fails(401);
        client.get("/campaigns").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn links_in_emails_do_not_replace_the_second_factor() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let account = agency.manager.account_id;
        let id = world.user(account, "anna", &[]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let anna = Client::login(&server, "anna").await;
        let links = format!("/accounts/{account}/users/{id}/password-links");
        let link = root.post(&links, json!({})).await.ok()["password_link"].clone();
        let link = link.as_str().unwrap();
        let path = format!("/password-links/{}", link.rsplit('/').next().unwrap());
        // Somebody who can read her email.
        let thief = Client::new(&server);
        let half = thief.put(&path, json!({ "password": "chosen by a thief" })).await.ok();
        assert_eq!((&half["is_new"], &half["has_app"]), (&json!(false), &json!(true)));
        thief.get("/session").await.fails(401);
        thief.post("/session/new-factor/app", json!({})).await.fails(403);
        anna.get("/session").await.fails(401);
        server.stop(&world).await;
    });
}

#[test]
fn recovery_codes_work_once_and_are_nowhere_to_read() {
    run(async |world: World| {
        anna(&world).await;
        let server = serve(&world).await;
        let mut device = Device::new();
        let codes = first_login(&Client::new(&server), &mut device, "anna").await;
        let rows = recovery_code::Entity::find().all(&world.db).await.unwrap();
        for code in &codes {
            assert!(rows.iter().all(|row| !row.digest.contains(code.as_str())));
        }
        let use_code = async |code: &str| {
            let client = Client::new(&server);
            client.post("/session", password_of("anna")).await.ok();
            let proof = json!({ "kind": "recovery_code", "code": code });
            let answer = client.post("/session/second-factor", proof).await;
            (client, answer.status)
        };
        let typed = codes[0].to_uppercase().replace('-', " ");
        let (client, status) = use_code(&typed).await;
        assert_eq!(status, 200);
        assert_eq!(client.get("/me/second-factor").await.ok()["recovery_codes"], 9);
        assert_eq!(use_code(&codes[0]).await.1, 422, "used up");
        assert_eq!(use_code("").await.1, 422);
        // Many browsers send the same code at once.
        let mut halves = Vec::new();
        for _ in 0..8 {
            let client = Client::new(&server);
            client.post("/session", password_of("anna")).await.ok();
            halves.push(client);
        }
        let proof = json!({ "kind": "recovery_code", "code": codes[1] });
        let attempts = halves.iter().map(|half| half.post("/session/second-factor", proof.clone()));
        let answers = futures_util::future::join_all(attempts).await;
        assert_eq!(answers.iter().filter(|answer| answer.status == 200).count(), 1, "{answers:?}");

        // New ones replace all old ones.
        client.post("/me/recovery-codes", json!({ "current_password": "x" })).await.fails(422);
        let password = json!({ "current_password": PASSWORD.as_str() });
        let new = client.post("/me/recovery-codes", password).await.ok();
        assert_eq!(new["codes"].as_array().unwrap().len(), 10);
        assert_eq!(use_code(&codes[2]).await.1, 422);
        assert_eq!(use_code(new["codes"][0].as_str().unwrap()).await.1, 200);
        server.stop(&world).await;
    });
}

#[test]
fn the_key_of_an_app_is_encrypted_and_lost_with_the_secret() {
    run(async |world: World| {
        anna(&world).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let key = app_of(&client).await;
        let secret = totp_rs::Secret::try_from_base32(&key).unwrap().as_bytes().to_vec();
        let mut redis = world.redis.clone();
        let questions: Vec<String> = redis.keys("question:app:*").await.unwrap();
        let waiting: String = redis.get(&questions[0]).await.unwrap();
        let list = serde_json::to_string(&secret).unwrap();
        assert!(!waiting.contains(&key) && !waiting.contains(list.trim_matches(['[', ']'])));
        let confirm = json!({ "code": app_code(&key, 0) });
        let codes = client.put("/session/new-factor/app", confirm).await.ok();
        let row = authenticator_app::Entity::find().one(&world.db).await.unwrap().unwrap();
        assert!(!row.secret.windows(secret.len()).any(|part| part == secret));
        assert!(!row.secret.windows(key.len()).any(|part| part == key.as_bytes()));
        server.stop(&world).await;

        let changed =
            |options: &mut reoxide_server::options::Options| options.secret = "y".repeat(40);
        let server = world.serve_with(changed).await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        client.post("/session/second-factor", code(&key, 1)).await.fails(422);
        let recovery = json!({ "kind": "recovery_code", "code": codes["codes"][0] });
        client.post("/session/second-factor", recovery).await.ok();
        server.stop(&world).await;
    });
}

#[test]
fn changes_need_the_password_and_end_other_sessions() {
    run(async |world: World| {
        anna(&world).await;
        let server = serve(&world).await;
        let mut device = Device::new();
        let client = Client::new(&server);
        first_login(&client, &mut device, "anna").await;
        let wrong = json!({ "current_password": "wrong", "name": "x" });
        let right = json!({ "current_password": PASSWORD.as_str() });
        let shown = client.get("/me/second-factor").await.ok();
        let first = format!("/me/passkeys/{}", shown["passkeys"][0]["id"]);
        for path in ["/me/passkeys/options", "/me/app", "/me/recovery-codes"] {
            let problem = client.post(path, wrong.clone()).await.fails(422);
            assert_eq!(problem["fields"]["current_password"], "The password is wrong", "{path}");
        }
        client.put(&first, wrong.clone()).await.fails(422);
        client.delete_with(&first, wrong.clone()).await.fails(422);
        client.delete_with("/me/app", wrong.clone()).await.fails(422);
        // Nor is there a way around the question.
        client.put("/me/app", json!({ "code": "123456" })).await.fails(409);

        // The last one has to stay.
        let refused = client.delete_with(&first, right.clone()).await.fails(409);
        assert_eq!(refused["message"], "The last second factor cannot be removed");
        assert_eq!(passkey::Entity::find().count(&world.db).await.unwrap(), 1);

        let elsewhere = async |device: &mut Device| {
            let client = Client::new(&server);
            passkey_login(&client, device).await.ok();
            client
        };
        // An app in addition.
        let other = elsewhere(&mut device).await;
        let key = client.post("/me/app", right.clone()).await.ok()["key"].clone();
        let key = key.as_str().unwrap().to_owned();
        other.get("/session").await.ok();
        client.put("/me/app", json!({ "code": app_code(&key, 0) })).await.ok();
        client.get("/session").await.ok();
        other.get("/session").await.fails(401);

        // A second passkey, named after the browser.
        let mut phone = Device::new();
        let options = client.post("/me/passkeys/options", right.clone()).await.ok();
        assert_eq!(options["publicKey"]["excludeCredentials"][0]["id"], device.id);
        let new = json!({ "name": "", "credential": phone.create(options) });
        let other = elsewhere(&mut device).await;
        client.post("/me/passkeys", new.clone()).await.ok();
        other.get("/session").await.fails(401);
        client.post("/me/passkeys", new).await.fails(409);
        let name = json!({ "name": " Phone ", "current_password": PASSWORD.as_str() });
        let shown = client.get("/me/second-factor").await.ok();
        assert_eq!(shown["passkeys"][1]["name"], "Passkey");
        let second = format!("/me/passkeys/{}", shown["passkeys"][1]["id"]);
        client.put(&second, name).await.ok();
        assert_eq!(client.get("/me/second-factor").await.ok()["passkeys"][1]["name"], "Phone");

        // Two requests that each leave one more.
        client.delete_with(&second, right.clone()).await.ok();
        passkey_login(&Client::new(&server), &mut phone).await.fails(409);
        let (one, two) = tokio::join!(
            client.delete_with(&first, right.clone()),
            client.delete_with("/me/app", right.clone()),
        );
        let left = passkey::Entity::find().count(&world.db).await.unwrap()
            + authenticator_app::Entity::find().count(&world.db).await.unwrap();
        assert_eq!(left, 1, "{one:?} {two:?}");
        server.stop(&world).await;
    });
}

#[test]
fn a_session_that_ends_during_a_change_does_not_come_back() {
    run(async |world: World| {
        let id = anna(&world).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        // An administrator resets the second factor, and has not finished yet.
        let reset = world.db.begin().await.unwrap();
        factors::reset(&reset, id).await.unwrap();
        let change =
            client.post("/me/recovery-codes", json!({ "current_password": PASSWORD.as_str() }));
        let finish = async {
            // The change has to have come as far as the lock. No builder knows this table.
            let waiting = "SELECT 1 FROM pg_stat_activity \
                WHERE datname = current_database() AND wait_event_type = 'Lock'";
            let waiting = Statement::from_string(DbBackend::Postgres, waiting);
            while world.db.query_one_raw(waiting.clone()).await.unwrap().is_none() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            reset.commit().await.unwrap();
        };
        let (answer, ()) = tokio::join!(change, finish);
        answer.fails(401);
        client.get("/session").await.fails(401);
        assert_eq!(recovery_code::Entity::find().count(&world.db).await.unwrap(), 0);
        server.stop(&world).await;
    });
}

#[test]
fn passkeys_of_others_are_out_of_reach() {
    run(async |world: World| {
        anna(&world).await;
        let other = world.agency().await.manager.account_id;
        world.user(other, "ben", &[]).await;
        let server = serve(&world).await;
        first_login(&Client::new(&server), &mut Device::new(), "anna").await;
        let hers = passkey::Entity::find().one(&world.db).await.unwrap().unwrap();
        let ben = Client::login(&server, "ben").await;
        let path = format!("/me/passkeys/{}", hers.id);
        let form = json!({ "name": "Mine", "current_password": PASSWORD.as_str() });
        ben.put(&path, form.clone()).await.fails(404);
        ben.delete_with(&path, form).await.fails(404);
        assert_eq!(passkey::Entity::find().one(&world.db).await.unwrap().unwrap(), hers);
        server.stop(&world).await;
    });
}

#[test]
fn the_password_cannot_be_guessed_in_the_preferences() {
    run(async |world: World| {
        anna(&world).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let wrong = json!({ "current_password": "wrong", "email": "a@example.com" });
        for _ in 0..10 {
            client.put("/me/email", wrong.clone()).await.fails(422);
        }
        let right = json!({ "current_password": PASSWORD.as_str() });
        client.post("/me/recovery-codes", right).await.fails(429);
        server.stop(&world).await;
    });
}

#[test]
fn administrators_help_people_who_have_lost_everything() {
    run(async |world: World| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        let root_id = world.user(admin, "root", &[]).await;
        let agency = world.agency().await;
        let account = agency.manager.account_id;
        let anna_id = world.user(account, "anna", &[]).await;
        world.user(account, "boss", &[reoxide_entity::enums::Permission::SuperAccount]).await;
        let server = world.serve().await;
        let root = Client::login(&server, "root").await;
        let anna = Client::login(&server, "anna").await;
        let boss = Client::login(&server, "boss").await;
        let path = format!("/accounts/{account}/users/{anna_id}/second-factor");
        boss.delete(&path).await.fails(403);
        root.delete(&format!("/accounts/{admin}/users/{anna_id}/second-factor")).await.fails(404);
        root.delete(&format!("/accounts/{admin}/users/{root_id}/second-factor")).await.fails(409);
        anna.get("/session").await.ok();
        let users = async || {
            let users = boss.get(&format!("/accounts/{account}/users")).await.ok();
            users["users"][0]["has_second_factor"].clone()
        };
        assert_eq!(users().await, true);
        root.delete(&path).await.ok();
        anna.get("/session").await.fails(401);
        assert_eq!(users().await, false);
        let apps = authenticator_app::Entity::find().all(&world.db).await.unwrap();
        assert!(apps.iter().all(|app| app.user_id != anna_id));
        let codes = recovery_code::Entity::find().all(&world.db).await.unwrap();
        assert!(codes.iter().all(|code| code.user_id != anna_id));
        let entry = audit_log::Entity::find().order_by_desc(audit_log::Column::Id);
        let entry = entry.one(&world.db).await.unwrap().unwrap();
        assert_eq!((entry.context.as_str(), entry.context_id), ("user", anna_id));
        assert_eq!(entry.details["fields"]["second_factor"], json!({ "from": true, "to": false }));
        let half = Client::new(&server).post("/session", password_of("anna")).await.ok();
        assert_eq!(half["is_new"], true, "she sets up a new one");

        // From the command line, if nobody can log in.
        reset_second_factor_of(&world.db, "ROOT").await.unwrap();
        root.get("/session").await.fails(401);
        assert!(reset_second_factor_of(&world.db, "nobody").await.is_err());
        let half = Client::new(&server).post("/session", password_of("root")).await.ok();
        assert_eq!(half["is_new"], true);
        server.stop(&world).await;
    });
}

#[test]
fn without_a_host_name_there_are_only_apps() {
    run(async |world: World| {
        anna(&world).await;
        let server = world.serve().await;
        let client = Client::new(&server);
        assert_eq!(client.get("/start").await.ok()["passkey_host"], Value::Null);
        client.post("/session/passkey", json!({})).await.fails(409);
        let half = client.post("/session", password_of("anna")).await.ok();
        assert_eq!(half["passkey_host"], Value::Null);
        client.post("/session/new-factor/passkey", json!({})).await.fails(409);
        client.second_half(&server, &half).await;
        assert_eq!(client.get("/me/second-factor").await.ok()["passkey_host"], Value::Null);
        server.stop(&world).await;
    });
}

#[test]
fn an_app_stays_while_the_passkeys_cannot_be_used_here() {
    run(async |world: World| {
        use sea_orm::{ActiveModelTrait, ActiveValue::Set};
        let id = anna(&world).await;
        let server = world.serve().await;
        let client = Client::login(&server, "anna").await;
        let laptop = passkey::ActiveModel {
            user_id: Set(id),
            credential_id: Set(vec![1, 2, 3]),
            name: Set("Laptop".into()),
            credential: Set(json!({})),
            created_at: Set(chrono::Utc::now()),
            ..Default::default()
        };
        laptop.insert(&world.db).await.unwrap();
        let remove = json!({ "current_password": PASSWORD.as_str() });
        let problem = client.delete_with("/me/app", remove).await.fails(409);
        assert_eq!(problem["message"], "The last second factor cannot be removed");
        server.stop(&world).await;
    });
}

#[test]
fn passkeys_are_only_asked_of_users_who_have_one() {
    run(async |world: World| {
        anna(&world).await;
        let server = serve(&world).await;
        Client::login(&server, "anna").await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let problem = client.post("/session/second-factor/passkey", json!({})).await.fails(409);
        assert_eq!(problem["message"], "There is no passkey");
        server.stop(&world).await;
    });
}

#[test]
fn passkeys_of_users_without_a_name_carry_the_username() {
    run(async |world: World| {
        use sea_orm::{ActiveModelTrait, ActiveValue::Set, IntoActiveModel};
        let id = anna(&world).await;
        let row = user::Entity::find_by_id(id).one(&world.db).await.unwrap().unwrap();
        let mut row = row.into_active_model();
        row.name = Set(String::new());
        row.update(&world.db).await.unwrap();
        let server = serve(&world).await;
        let client = Client::new(&server);
        client.post("/session", password_of("anna")).await.ok();
        let options = client.post("/session/new-factor/passkey", json!({})).await.ok();
        assert_eq!(options["publicKey"]["user"]["displayName"], "anna");
        server.stop(&world).await;
    });
}

#[test]
fn an_app_can_go_while_a_passkey_is_left() {
    run(async |world: World| {
        anna(&world).await;
        let server = serve(&world).await;
        let mut device = Device::new();
        let client = Client::new(&server);
        first_login(&client, &mut device, "anna").await;
        let right = json!({ "current_password": PASSWORD.as_str() });
        let key = client.post("/me/app", right.clone()).await.ok()["key"].clone();
        let code = json!({ "code": app_code(key.as_str().unwrap(), 0) });
        client.put("/me/app", code).await.ok();
        assert_eq!(authenticator_app::Entity::find().count(&world.db).await.unwrap(), 1);
        assert_eq!(client.delete_with("/me/app", right).await.status, 204);
        assert_eq!(authenticator_app::Entity::find().count(&world.db).await.unwrap(), 0);
        client.get("/session").await.ok();
        server.stop(&world).await;
    });
}
