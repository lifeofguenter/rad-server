//! A running server: maintenance once per interval, new data for delivery, and what it does when
//! a part of it fails.

mod common;

use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime};

use chrono::Utc;
use common::{LOG, World, browser, eventually, run, waiting_for_locks};
use redis::AsyncCommands;
use reoxide_entity::enums::{CampaignStatus, MaintenanceKind, ZoneKind};
use reoxide_entity::{
    account_user, ad_stat, advertiser, banner_zone, campaign, maintenance_run, setting, upload,
    user, zone,
};
use reoxide_server::app::App;
use reoxide_server::delivery::geo::GeoDetail;
use reoxide_server::maintenance;
use reoxide_server::maxmind::{self, MaxMind};
use reoxide_server::options::{Options, Role};
use reoxide_server::settings::Settings;
use sea_orm::sea_query::{Expr, ExprTrait, Func, Query};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel,
    PaginatorTrait, QueryFilter, QuerySelect, TransactionTrait,
};
use serde_json::json;
use testcontainers_modules::redis::Redis;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use tokio_util::sync::CancellationToken;

fn logged(text: &str) -> bool {
    LOG.lock().contains(text)
}

/// Waits for the scheduler, which looks every five seconds.
async fn soon<T>(mut probe: impl AsyncFnMut() -> Option<T>) -> T {
    for _ in 0..1200 {
        if let Some(found) = probe().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("it did not happen in time");
}

/// Storage that cannot be reached, and fails at once.
fn unreachable_storage(options: &mut Options) {
    options.storage.s3_endpoint = Some("http://127.0.0.1:1".into());
    options.storage.s3_access_key_id = Some("x".into());
    options.storage.s3_secret_access_key = Some("x".into());
}

async fn app(world: &World, change: impl FnOnce(&mut Options)) -> std::sync::Arc<App> {
    let mut options = world.options("http://127.0.0.1").await;
    unreachable_storage(&mut options);
    change(&mut options);
    App::start(options).await.unwrap().0
}

/// Stands in for MaxMind. It knows the account 42 with the key `right-key`, does not say when
/// its database was published, and has an archive without one in it.
async fn maxmind_server() -> String {
    use axum::http::{HeaderMap, Method, StatusCode};
    let download = async |method: Method, headers: HeaderMap| {
        // 42:right-key
        if headers.get("authorization").is_none_or(|value| value != "Basic NDI6cmlnaHQta2V5") {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if method == Method::HEAD {
            return Ok(Vec::new());
        }
        let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut archive = tar::Builder::new(gzip);
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        let path = "GeoLite2-City_20261218/LICENSE.txt";
        archive.append_data(&mut header, path, b"text".as_slice()).unwrap();
        Ok(archive.into_inner().unwrap().finish().unwrap())
    };
    let path = "/geoip/databases/GeoLite2-City/download";
    let router = axum::Router::new().route(path, axum::routing::get(download));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(axum::serve(listener, router).into_future());
    url
}

/// An advertiser who wants to hear about its campaign, which ended an hour ago.
async fn ended_campaign(world: &World) -> campaign::Model {
    let mut settings = Settings::load(&world.db).await.unwrap();
    settings.email.from_name = "Ad Operations".into();
    settings.email.from_address = "ads@server.example".into();
    settings.save(&world.db).await.unwrap();
    let agency = world.agency().await;
    let mut advertiser: advertiser::ActiveModel = agency.advertiser.clone().into();
    advertiser.email = Set("alex@shop.example".into());
    advertiser.report_status_changes = Set(true);
    advertiser.update(&world.db).await.unwrap();
    let campaign = world.campaign(&agency, 0).await;
    let mut ended = campaign.into_active_model();
    ended.ends_at = Set(Some(Utc::now() - chrono::Duration::hours(1)));
    ended.update(&world.db).await.unwrap()
}

#[test]
fn what_fails_after_a_run_is_logged_and_does_not_stop_the_rest() {
    run(async |world| {
        let campaign = ended_campaign(&world).await;
        // Somebody of the advertiser, whose permissions this version cannot read.
        let robin = user::ActiveModel {
            username: Set("robin".into()),
            name: Set("Robin".into()),
            email: Set("robin@shop.example".into()),
            ..Default::default()
        };
        let robin = robin.insert(&world.db).await.unwrap();
        let advertiser = advertiser::Entity::find_by_id(campaign.advertiser_id);
        let advertiser = advertiser.one(&world.db).await.unwrap().unwrap();
        world.link_user(robin.id, advertiser.account_id, &[]).await;
        account_user::Entity::update_many()
            .col_expr(account_user::Column::Permissions, Expr::value(json!({ "all": true })))
            .exec(&world.db)
            .await
            .unwrap();
        // A file nobody has used for two days, in storage that cannot be reached.
        let old = upload::ActiveModel {
            path: Set("old.png".into()),
            unused_since: Set(Some(Utc::now() - chrono::Duration::days(2))),
        };
        upload::Entity::insert(old).exec_without_returning(&world.db).await.unwrap();
        // An account at MaxMind whose key was sealed with another SECRET.
        let lost = MaxMind {
            account_id: "42".into(),
            license_key: "c2VhbGVkIGVsc2V3aGVyZQ==".into(),
            ..MaxMind::default()
        };
        lost.save(&world.db).await.unwrap();

        let app = app(&world, |options| options.smtp_url = Some("smtp://127.0.0.1:1".into()));
        let app = app.await;
        let stop = CancellationToken::new();
        let scheduler = tokio::spawn(maintenance::schedule(app.clone(), stop.clone()));
        let problem = soon(async || {
            let found = MaxMind::load(&world.db).await.unwrap();
            Some(found.problem).filter(|problem| !problem.is_empty())
        });
        assert_eq!(problem.await, "The database could not be downloaded");
        for message in [
            "not all emails could be written",
            "unused files are deleted later",
            "SECRET has changed, so the key is lost",
        ] {
            soon(async || logged(message).then_some(())).await;
        }
        let row = campaign::Entity::find_by_id(campaign.id).one(&world.db).await.unwrap();
        assert_eq!(row.unwrap().status, CampaignStatus::Expired);
        assert_eq!(upload::Entity::find().count(&world.db).await.unwrap(), 1, "tried again later");
        let version: Option<i64> = world.redis.clone().get("{reoxide}:version").await.unwrap();
        assert_eq!(version, Some(1), "the other servers know of the run");
        stop.cancel();
        scheduler.await.unwrap();
    });
}

#[test]
fn maintenance_that_fails_is_tried_again_and_an_account_from_the_start_at_once() {
    run(async |world| {
        let maxmind_url = maxmind_server().await;
        let app = app(&world, |options| {
            options.maxmind_url = maxmind_url;
            options.maxmind_account_id = Some("42".into());
            options.maxmind_license_key = Some("wrong-key".into());
        });
        let app = app.await;
        // Settings that this version cannot read.
        let broken = setting::ActiveModel {
            name: Set("priority".into()),
            value: Set(json!({ "interval_minutes": "an hour" })),
        };
        setting::Entity::insert(broken).exec_without_returning(&world.db).await.unwrap();
        let stop = CancellationToken::new();
        let scheduler = tokio::spawn(maintenance::schedule(app.clone(), stop.clone()));
        let problem = eventually(async || {
            let found = MaxMind::load(&world.db).await.unwrap();
            Some(found.problem).filter(|problem| !problem.is_empty())
        });
        assert_eq!(problem.await, "MaxMind does not accept this account ID and license key");
        // Logged once the look has let go of its lock, a moment after the problem is stored.
        eventually(async || logged("there is no GeoIP database yet").then_some(())).await;
        soon(async || logged("maintenance failed and will be repeated").then_some(())).await;
        assert_eq!(maintenance_run::Entity::find().count(&world.db).await.unwrap(), 0);

        setting::Entity::delete_by_id("priority").exec(&world.db).await.unwrap();
        let done = soon(async || {
            let runs = maintenance_run::Entity::find()
                .filter(maintenance_run::Column::Kind.eq(MaintenanceKind::Priority))
                .one(&world.db)
                .await
                .unwrap();
            runs.filter(|run| run.updated_to.is_some())
        });
        assert_eq!(done.await.error, "");
        stop.cancel();
        scheduler.await.unwrap();
    });
}

#[test]
fn a_mail_server_that_does_not_answer_does_not_keep_the_server_from_stopping() {
    run(async |world| {
        ended_campaign(&world).await;
        // Accepts connections and then says nothing.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("smtp://{}", silent.local_addr().unwrap());
        let app = app(&world, |options| options.smtp_url = Some(url)).await;
        let stop = CancellationToken::new();
        let scheduler = tokio::spawn(maintenance::schedule(app.clone(), stop.clone()));
        let waiting = tokio::time::timeout(Duration::from_secs(30), silent.accept()).await;
        let _connection = waiting.expect("an email is on its way").unwrap();
        stop.cancel();
        tokio::time::timeout(Duration::from_secs(30), scheduler).await.unwrap().unwrap();
        assert!(logged("emails are not sent, or files not deleted left=1"));
    });
}

/// Held by whoever does maintenance, as `maintenance::try_lock` takes it.
const MAINTENANCE: i64 = 7_265_110;
/// Held by whoever looks for a database at MaxMind.
const MAXMIND: i64 = 7_265_111;

/// Takes a lock as another server would, if nobody holds it.
async fn try_lock(world: &World, key: i64) -> Option<sea_orm::DatabaseTransaction> {
    let held = world.db.begin().await.unwrap();
    let lock = Func::cust("pg_try_advisory_xact_lock").arg(key);
    let query = Query::select().expr_as(lock, "locked").to_owned();
    let row = held.query_one(&query).await.unwrap().unwrap();
    row.try_get::<bool>("", "locked").unwrap().then_some(held)
}

async fn hold_maintenance_lock(world: &World) -> sea_orm::DatabaseTransaction {
    try_lock(world, MAINTENANCE).await.expect("nobody holds it")
}

/// Ends the connection that holds a lock, as Postgres does with one that is idle for too long.
async fn end_holder_of(world: &World, key: i64) {
    let here = Query::select()
        .column("oid")
        .from("pg_database")
        .and_where(Expr::col("datname").eq(Func::cust("current_database")))
        .to_owned();
    let holder = Query::select()
        .column("pid")
        .from("pg_locks")
        .and_where(Expr::col("locktype").eq("advisory"))
        .and_where(Expr::col("objid").eq(key))
        .and_where(Expr::col("granted").eq(true))
        .and_where(Expr::col("database").in_subquery(here))
        .to_owned();
    let row = world.db.query_one(&holder).await.unwrap().expect("somebody holds it");
    let pid: i32 = row.try_get("", "pid").unwrap();
    let end = Func::cust("pg_terminate_backend").arg(pid);
    let ended = world.db.query_one(&Query::select().expr_as(end, "ended").to_owned()).await;
    assert!(ended.unwrap().unwrap().try_get::<bool>("", "ended").unwrap());
}

#[test]
fn a_long_run_keeps_its_lock_and_its_news_even_if_the_lock_is_lost() {
    run(async |world| {
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "ad").await;
        world.link(&banner, &zone).await;
        // As some managed databases do, Postgres ends transactions that are idle for 3 seconds.
        let idle = "options=-c%20idle_in_transaction_session_timeout%3D3000";
        let url = format!("{}?{idle}", world.database_url);
        let app = app(&world, |options| options.database.database_url = url).await;
        // The run waits for this before it sets the priorities.
        let pause = world.db.begin().await.unwrap();
        banner_zone::Entity::find().lock_exclusive().all(&pause).await.unwrap();
        let running = tokio::spawn({
            let app = app.clone();
            async move { maintenance::run_if_due(&app, Utc::now()).await }
        });
        eventually(async || (waiting_for_locks(&world).await == 1).then_some(())).await;
        // Longer than Postgres lets a transaction be idle.
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert!(try_lock(&world, MAINTENANCE).await.is_none(), "still held");

        end_holder_of(&world, MAINTENANCE).await;
        eventually(async || logged("a lock ended before its work was done").then_some(())).await;
        pause.commit().await.unwrap();
        let news = running.await.unwrap().unwrap();
        assert!(news.is_some(), "what changed is still told");
        assert!(logged("the maintenance lock ended before the run"));
    });
}

#[test]
fn a_server_that_starts_while_another_looks_at_maxmind_leaves_it_to_that_one() {
    run(async |world| {
        let maxmind_url = maxmind_server().await;
        let app = app(&world, |options| {
            options.maxmind_url = maxmind_url;
            options.maxmind_account_id = Some("42".into());
            options.maxmind_license_key = Some("right-key".into());
        });
        let app = app.await;
        let other_server = try_lock(&world, MAXMIND).await.unwrap();
        maxmind::update_if_due(&app, Utc::now()).await.unwrap();
        assert_eq!(MaxMind::load(&world.db).await.unwrap(), MaxMind::default(), "not looked at");
        other_server.commit().await.unwrap();
        let error = maxmind::update_if_due(&app, Utc::now()).await.unwrap_err();
        assert_eq!(format!("{error:#}"), "there is no database in the archive");
    });
}

#[test]
fn a_look_at_maxmind_lets_go_of_its_lock_once_it_is_done() {
    run(async |world| {
        let app = app(&world, |_| {}).await;
        // Whether a lock outlives its look depends on when the pool takes its connection back.
        for look in 1..=30 {
            maxmind::update_if_due(&app, Utc::now()).await.unwrap();
            // As the next look of this server takes it.
            let next = app.db.begin().await.unwrap();
            let lock = Func::cust("pg_try_advisory_xact_lock").arg(MAXMIND);
            let query = Query::select().expr_as(lock, "locked").to_owned();
            let row = next.query_one(&query).await.unwrap().unwrap();
            let locked = row.try_get::<bool>("", "locked").unwrap();
            next.commit().await.unwrap();
            assert!(locked, "look {look}: the next one may look at once");
        }
    });
}

#[test]
fn health_is_told_at_once_while_nothing_else_answers() {
    run(async |world| {
        let redis = Redis::default().with_tag("8-alpine").start().await.unwrap();
        let port = redis.get_host_port_ipv4(6379).await.unwrap();
        let app = app(&world, |options| options.redis_url = format!("redis://127.0.0.1:{port}"));
        let app = app.await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let router = reoxide_server::http::router(app.clone());
        let service = router.into_make_service_with_connect_info::<SocketAddr>();
        tokio::spawn(axum::serve(listener, service).into_future());
        // Every connection is in use, and Redis has gone away.
        let mut busy = Vec::new();
        for _ in 0..20 {
            busy.push(app.db.begin().await.unwrap());
        }
        redis.stop().await.unwrap();
        for _ in 0..2 {
            let started = Instant::now();
            let ready = reqwest::get(format!("{server}/healthz/readiness")).await.unwrap();
            assert_eq!(ready.status(), 503);
            let ready = ready.json::<serde_json::Value>().await.unwrap();
            assert_eq!(ready, json!({ "redis": false, "database": false, "storage": false }));
            assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        }
        // Nothing would come back if the server were restarted.
        let alive = reqwest::get(format!("{server}/healthz/liveness")).await.unwrap();
        assert_eq!((alive.status().as_u16(), alive.text().await.unwrap().as_str()), (200, "ok"));
        // Queries give up too, rather than after half a minute.
        let started = Instant::now();
        assert!(app.db.ping().await.is_err());
        assert!(started.elapsed() < Duration::from_secs(15), "{:?}", started.elapsed());
    });
}

#[test]
fn changes_reach_delivery_while_a_geoip_database_is_on_its_way() {
    run(async |world| {
        world.postpone_maintenance().await;
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "first ad").await;
        world.link(&banner, &zone).await;
        // A bucket that takes requests and never answers.
        let bucket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", bucket.local_addr().unwrap());
        let ads = world.serve_with(|options| {
            options.roles = vec![Role::Delivery];
            unreachable_storage(options);
            options.storage.s3_endpoint = Some(endpoint);
        });
        let ads = ads.await;
        let publisher = app(&world, |_| {}).await;
        let account =
            MaxMind { account_id: "42".into(), file: "geoip-slow".into(), ..MaxMind::default() };
        account.save(&world.db).await.unwrap();
        publisher.publish_change().await;
        let asking = tokio::time::timeout(Duration::from_secs(30), bucket.accept()).await;
        let _asking = asking.expect("the database is asked for").unwrap();

        let mut changed = banner.into_active_model();
        changed.html = Set("second ad".into());
        changed.update(&world.db).await.unwrap();
        publisher.publish_change().await;
        let frame = format!("/d/frame?zoneid={}", zone.id);
        let shown = async || ads.get(&browser(), &frame).await.text().await.unwrap();
        // The database is still on its way, and no second download has been started for it.
        eventually(async || shown().await.contains("second ad").then_some(())).await;
        ads.stop(&world).await;
    });
}

/// The last command of each connection to the Redis database of the test.
async fn redis_commands(world: &World) -> Vec<String> {
    let database = world.redis_url.rsplit('/').next().unwrap();
    let list = redis::cmd("CLIENT").arg("LIST").to_owned();
    let clients: String = list.query_async(&mut world.redis.clone()).await.unwrap();
    let in_database = format!(" db={database} ");
    let command = |line: &str| {
        let (_, rest) = line.split_once(" cmd=")?;
        rest.split(' ').next().map(str::to_owned)
    };
    clients.lines().filter(|line| line.contains(&in_database)).filter_map(command).collect()
}

#[test]
fn a_request_for_priorities_waits_while_another_server_works_on_them() {
    run(async |world| {
        world.postpone_maintenance().await;
        let app = app(&world, |_| {}).await;
        app.request_priorities().await;
        let other_server = hold_maintenance_lock(&world).await;
        let stop = CancellationToken::new();
        let scheduler = tokio::spawn(maintenance::schedule(app.clone(), stop.clone()));
        // It has looked for the request, and left it for later.
        soon(async || redis_commands(&world).await.contains(&"exists".into()).then_some(())).await;
        let requested: bool = world.redis.clone().exists("priorities:requested").await.unwrap();
        assert!(requested);
        other_server.commit().await.unwrap();
        soon(async || {
            let requested: bool = world.redis.clone().exists("priorities:requested").await.unwrap();
            (!requested).then_some(())
        })
        .await;
        stop.cancel();
        scheduler.await.unwrap();
    });
}

#[test]
fn a_replaced_geoip_file_is_opened_again() {
    run(async |world| {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("places.mmdb");
        std::fs::write(&path, include_bytes!("data/maxmind/GeoIP2-City-Test.mmdb")).unwrap();
        let app = app(&world, |options| options.geoip_databases = vec![path.clone()]).await;
        assert_eq!(app.geo.load().details(), [GeoDetail::Country, GeoDetail::City]);
        let other = include_bytes!("data/maxmind/GeoIP2-Connection-Type-Test.mmdb");
        std::fs::write(&path, other).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        app.reload().await.unwrap();
        assert_eq!(app.geo.load().details(), [GeoDetail::ConnectionType]);
    });
}

#[test]
fn a_downloaded_geoip_database_that_cannot_be_read_leaves_the_one_in_use() {
    run(async |world| {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("places.mmdb");
        std::fs::write(&path, include_bytes!("data/maxmind/GeoIP2-City-Test.mmdb")).unwrap();
        // In storage that cannot be reached.
        let elsewhere = MaxMind {
            account_id: "42".into(),
            file: "geoip-elsewhere".into(),
            ..MaxMind::default()
        };
        elsewhere.save(&world.db).await.unwrap();
        let app = app(&world, |options| options.geoip_databases = vec![path.clone()]).await;
        let geo = app.geo.load();
        assert_eq!(
            (geo.downloaded(), geo.details()),
            ("", vec![GeoDetail::Country, GeoDetail::City])
        );
        assert!(logged("the GeoIP database cannot be loaded"));
    });
}

#[test]
fn a_download_without_a_database_is_not_used() {
    run(async |world| {
        let maxmind_url = maxmind_server().await;
        let app = app(&world, |options| {
            options.maxmind_url = maxmind_url;
            options.maxmind_account_id = Some("42".into());
            options.maxmind_license_key = Some("right-key".into());
        });
        let app = app.await;
        let error = maxmind::update_if_due(&app, Utc::now()).await.unwrap_err();
        assert_eq!(format!("{error:#}"), "there is no database in the archive");
        let stored = MaxMind::load(&world.db).await.unwrap();
        assert_eq!(
            (stored.file.as_str(), stored.problem.as_str()),
            ("", "The database could not be downloaded")
        );
    });
}

#[test]
fn unreadable_settings_of_maxmind_keep_the_server_from_starting() {
    run(async |world| {
        let broken = setting::ActiveModel { name: Set("maxmind".into()), value: Set(json!("42")) };
        setting::Entity::insert(broken).exec_without_returning(&world.db).await.unwrap();
        let options = world.options("http://127.0.0.1").await;
        let error = App::start(options).await.err().unwrap();
        let expected =
            "invalid settings of MaxMind: invalid type: string \"42\", expected struct MaxMind";
        assert!(error.to_string().contains(expected), "{error}");
    });
}

#[test]
fn a_forgotten_account_is_gone_even_if_its_file_cannot_be_deleted() {
    run(async |world| {
        let account =
            MaxMind { account_id: "42".into(), file: "geoip-old".into(), ..MaxMind::default() };
        account.save(&world.db).await.unwrap();
        let app = app(&world, |_| {}).await;
        maxmind::remove(&app, account).await.unwrap();
        assert_eq!(MaxMind::load(&world.db).await.unwrap(), MaxMind::default());
        assert!(logged("the old GeoIP database is still in the bucket"));
        let version: Option<i64> = world.redis.clone().get("{reoxide}:version").await.unwrap();
        assert_eq!(version, Some(1), "the other servers forget it too");
    });
}

#[test]
fn an_account_without_a_database_is_simply_forgotten() {
    run(async |world| {
        let account = MaxMind { account_id: "42".into(), ..MaxMind::default() };
        account.save(&world.db).await.unwrap();
        let app = app(&world, |_| {}).await;
        maxmind::remove(&app, account).await.unwrap();
        assert_eq!(MaxMind::load(&world.db).await.unwrap(), MaxMind::default());
    });
}

#[test]
fn statistics_are_stored_once_per_interval() {
    run(async |world| {
        world.postpone_maintenance().await;
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "ad").await;
        world.link(&banner, &zone).await;
        let server = world.serve_with(|options| {
            options.roles = vec![Role::Delivery, Role::Maintenance];
            options.store_interval = 1;
        });
        let server = server.await;
        let frame = format!("/d/frame?zoneid={}", zone.id);
        let page = server.get(&browser(), &frame).await.text().await.unwrap();
        // The view is counted once the page shows the ad.
        let marker = format!("{}/d/view", server.url);
        let start = page.find(&marker).unwrap_or_else(|| panic!("no view in {page}"));
        let view = page[start..].split(['\'', '"']).next().unwrap();
        let view = html_escape::decode_html_entities(view).into_owned();
        assert_eq!(browser().get(view).send().await.unwrap().status(), 200);
        let stored = eventually(async || {
            let rows = ad_stat::Entity::find().all(&world.db).await.unwrap();
            let counts = rows.iter().map(|row| (row.banner_id, row.impressions));
            Some(counts.collect::<Vec<_>>()).filter(|counts| !counts.is_empty())
        });
        assert_eq!(stored.await, [(banner.id, 1)]);
        server.stop(&world).await;
    });
}

/// May read anything, but neither run scripts nor change keys. Its password comes by itself.
async fn read_only_redis(world: &World) -> impl Fn(&mut Options) {
    let name = format!("reader-{}", uuid::Uuid::now_v7().simple());
    let mut redis = world.redis.clone();
    let rules = ["on", ">secret", "~*", "&*", "+@all", "-@scripting", "-@write"];
    let command = redis::cmd("ACL").arg("SETUSER").arg(&name).arg(&rules).to_owned();
    command.query_async::<()>(&mut redis).await.unwrap();
    let url = world.redis_url.replacen("redis://", &format!("redis://{name}@"), 1);
    move |options: &mut Options| {
        options.redis_url = url.clone();
        options.redis_password = Some("secret".into());
    }
}

#[test]
fn a_server_that_may_not_write_to_redis_keeps_running_and_says_so() {
    run(async |world| {
        world.postpone_maintenance().await;
        let bucket = world.bucket().await;
        let reader = read_only_redis(&world).await;
        let server = world.serve_with(|options| {
            reader(options);
            options.storage = bucket.options();
            options.roles = vec![Role::Delivery, Role::Maintenance];
            options.store_interval = 1;
        });
        let server = server.await;
        let ready = server.get(&browser(), "/healthz/readiness").await;
        assert_eq!(ready.status(), 200);
        let ready = ready.json::<serde_json::Value>().await.unwrap();
        assert_eq!(ready, json!({ "redis": true, "database": true, "storage": true }));
        let app = app(&world, reader).await;
        app.publish_change().await;
        app.request_priorities().await;
        for message in [
            "other servers learn about the change later",
            "priorities are worked out in the next interval",
            "statistics are stored later",
        ] {
            soon(async || logged(message).then_some(())).await;
        }
        server.stop(&world).await;
    });
}

#[test]
fn an_old_snapshot_stays_in_use_while_the_data_cannot_be_read() {
    run(async |world| {
        world.postpone_maintenance().await;
        let agency = world.agency().await;
        let zone = world.zone(&agency).await;
        let campaign = world.campaign(&agency, 0).await;
        let banner = world.html_banner(&campaign, "first ad").await;
        world.link(&banner, &zone).await;
        let ads = world.serve_with(|options| options.roles = vec![Role::Delivery]).await;
        let office = world.serve_with(|options| options.roles = vec![Role::Admin]).await;
        let frame = format!("/d/frame?zoneid={}", zone.id);
        let shown = async || ads.get(&browser(), &frame).await.text().await.unwrap();
        assert!(shown().await.contains("first ad"));
        let page = office.get(&browser(), &frame).await.text().await.unwrap();
        assert!(!page.contains("first ad"), "no ads there: {page}");
        assert_eq!(ads.get(&browser(), "/api/start").await.status(), 404, "no admin here");
        assert_eq!(office.get(&browser(), "/api/start").await.status(), 200);
        let publisher = app(&world, |_| {}).await;

        // A zone of a kind that this version does not know, as if written by a newer one.
        let unknown = zone::ActiveModel {
            website_id: Set(agency.website.id),
            name: Set("Unknown".into()),
            kind: Set(ZoneKind::Banner),
            ..Default::default()
        };
        let unknown = unknown.insert(&world.db).await.unwrap();
        zone::Entity::update_many()
            .col_expr(zone::Column::Kind, Expr::value("hologram"))
            .filter(zone::Column::Id.eq(unknown.id))
            .exec(&world.db)
            .await
            .unwrap();
        let mut changed = banner.clone().into_active_model();
        changed.html = Set("second ad".into());
        changed.update(&world.db).await.unwrap();
        publisher.publish_change().await;
        soon(async || logged("changes cannot be loaded").then_some(())).await;
        assert!(shown().await.contains("first ad"));

        zone::Entity::delete_by_id(unknown.id).exec(&world.db).await.unwrap();
        publisher.publish_change().await;
        eventually(async || shown().await.contains("second ad").then_some(())).await;
        ads.stop(&world).await;
        office.stop(&world).await;
    });
}
