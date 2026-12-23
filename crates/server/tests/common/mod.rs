//! Real Postgres, Redis and S3 storage for tests. The containers are shared by all tests that run at the same
//! time and removed after the last one. Every test gets its own databases.

#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;

use redis::aio::ConnectionManager;
use reoxide_entity::enums::*;
use reoxide_entity::{
    account, account_user, advertiser, authenticator_app, banner, banner_zone, campaign,
    maintenance_run, manager, user, website, zone,
};
use reoxide_migration::{Migrator, MigratorTrait};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Database, DatabaseConnection, EntityTrait,
};
use testcontainers_modules::testcontainers::core::ExecCommand;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::{postgres::Postgres, redis::Redis, rustfs::RustFS};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex, OnceCell};

/// One runtime for all tests, because connections and containers outlive a single test.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| Runtime::new().unwrap());
static CONTAINERS: Mutex<Weak<Containers>> = Mutex::const_new(Weak::new());
static NEXT: AtomicU32 = AtomicU32::new(1);

struct Containers {
    postgres: ContainerAsync<Postgres>,
    redis: ContainerAsync<Redis>,
    /// Only few tests need it.
    storage: OnceCell<ContainerAsync<RustFS>>,
}

const STORAGE_USER: (&str, &str) = ("test-access", "test-secret-key");

impl Containers {
    async fn get() -> Arc<Self> {
        let mut shared = CONTAINERS.lock().await;
        if let Some(containers) = shared.upgrade() {
            return containers;
        }
        let postgres = Postgres::default().with_tag("18-alpine").with_cmd([
            "postgres",
            "-c",
            "fsync=off",
            "-c",
            "max_connections=500",
        ]);
        let redis = Redis::default().with_tag("8-alpine").with_cmd([
            "redis-server",
            "--databases",
            "500",
            "--save",
            "",
        ]);
        let (postgres, redis) = tokio::join!(postgres.start(), redis.start());
        let containers = Arc::new(Self {
            postgres: postgres.unwrap(),
            redis: redis.unwrap(),
            storage: OnceCell::new(),
        });
        *shared = Arc::downgrade(&containers);
        containers
    }
}

pub struct World {
    pub db: DatabaseConnection,
    pub database_url: String,
    pub redis: ConnectionManager,
    pub redis_url: String,
    pub apps: Apps,
    containers: Arc<Containers>,
}

/// The authenticator apps of all users, with their secrets by username.
pub type Apps = Arc<parking_lot::Mutex<HashMap<String, String>>>;

/// The half minute we are in, as authenticator apps count them.
pub fn app_step() -> i64 {
    chrono::Utc::now().timestamp() / 30
}

pub fn app_code_at(key: &str, step: i64) -> String {
    let secret = totp_rs::Secret::try_from_base32(key).unwrap();
    let totp = totp_rs::Builder::new().with_secret(secret).with_account_name("test").build();
    totp.unwrap().generate(step as u64 * 30).to_string()
}

/// What an authenticator app shows, now or some steps later. Never the same code for sure: the next
/// step can begin at any time.
pub fn app_code(key: &str, steps: i64) -> String {
    app_code_at(key, app_step() + steps)
}

/// What all servers of this test program have logged.
pub static LOG: parking_lot::Mutex<String> = parking_lot::Mutex::new(String::new());

struct Log;

impl std::io::Write for Log {
    fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
        let text = String::from_utf8_lossy(line);
        LOG.lock().push_str(&text);
        // It also appears with the output of a failed test.
        print!("{text}");
        Ok(line.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn run<F: Future<Output = ()>>(test: impl FnOnce(World) -> F) {
    let filter = tracing_subscriber::EnvFilter::new("warn");
    let log = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false);
    let log = log.with_writer(|| Log);
    log.try_init().ok();
    RUNTIME.block_on(async {
        let world = World::new().await;
        let containers = world.containers.clone();
        test(world).await;
        drop(containers);
    });
}

impl World {
    async fn new() -> Self {
        let containers = Containers::get().await;
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let port = containers.postgres.get_host_port_ipv4(5432).await.unwrap();
        let server = format!("postgres://postgres:postgres@127.0.0.1:{port}");
        let admin = Database::connect(format!("{server}/postgres")).await.unwrap();
        admin.execute_unprepared(&format!("CREATE DATABASE test_{number}")).await.unwrap();
        admin.close().await.unwrap();
        let database_url = format!("{server}/test_{number}");
        let db = Database::connect(&database_url).await.unwrap();
        Migrator::up(&db, None).await.unwrap();
        let port = containers.redis.get_host_port_ipv4(6379).await.unwrap();
        let redis_url = format!("redis://127.0.0.1:{port}/{number}");
        let client = redis::Client::open(redis_url.as_str()).unwrap();
        let redis = client.get_connection_manager().await.unwrap();
        Self { db, database_url, redis, redis_url, apps: Apps::default(), containers }
    }

    pub async fn account(&self, kind: AccountKind, name: &str) -> i64 {
        let row =
            account::ActiveModel { kind: Set(kind), name: Set(name.into()), ..Default::default() };
        row.insert(&self.db).await.unwrap().id
    }

    /// A manager with one advertiser and one website.
    pub async fn agency(&self) -> Agency {
        let manager = manager::ActiveModel {
            account_id: Set(self.account(AccountKind::Manager, "Manager").await),
            name: Set("Manager".into()),
            status: Set(ManagerStatus::Active),
            ..Default::default()
        };
        let manager = manager.insert(&self.db).await.unwrap();
        let advertiser = advertiser::ActiveModel {
            manager_id: Set(manager.id),
            account_id: Set(self.account(AccountKind::Advertiser, "Advertiser").await),
            name: Set("Advertiser".into()),
            ..Default::default()
        };
        let advertiser = advertiser.insert(&self.db).await.unwrap();
        let website = website::ActiveModel {
            manager_id: Set(manager.id),
            account_id: Set(self.account(AccountKind::Website, "Website").await),
            name: Set("Website".into()),
            url: Set("https://site.example".into()),
            ..Default::default()
        };
        let website = website.insert(&self.db).await.unwrap();
        Agency { manager, advertiser, website }
    }

    pub async fn campaign(&self, agency: &Agency, priority: i16) -> campaign::Model {
        let row = campaign::ActiveModel {
            advertiser_id: Set(agency.advertiser.id),
            name: Set("Campaign".into()),
            status: Set(CampaignStatus::Running),
            priority: Set(priority),
            ..Default::default()
        };
        row.insert(&self.db).await.unwrap()
    }

    pub async fn html_banner(&self, campaign: &campaign::Model, html: &str) -> banner::Model {
        let row = banner::ActiveModel {
            campaign_id: Set(campaign.id),
            kind: Set(BannerKind::Html),
            name: Set("Banner".into()),
            status: Set(BannerStatus::Running),
            width: Set(468),
            height: Set(60),
            html: Set(html.into()),
            click_url: Set("https://shop.example/landing".into()),
            ..Default::default()
        };
        row.insert(&self.db).await.unwrap()
    }

    /// The campaign a banner is in, or 0 for blank impressions.
    pub async fn campaign_of(&self, banner_id: i64) -> i64 {
        let row = banner::Entity::find_by_id(banner_id).one(&self.db).await.unwrap();
        row.map_or(0, |banner| banner.campaign_id)
    }

    pub async fn zone(&self, agency: &Agency) -> zone::Model {
        let row = zone::ActiveModel {
            website_id: Set(agency.website.id),
            name: Set("Zone".into()),
            kind: Set(ZoneKind::Banner),
            width: Set(Some(468)),
            height: Set(Some(60)),
            ..Default::default()
        };
        row.insert(&self.db).await.unwrap()
    }

    pub async fn link(&self, banner: &banner::Model, zone: &zone::Model) {
        let row = banner_zone::ActiveModel {
            banner_id: Set(banner.id),
            zone_id: Set(zone.id),
            ..Default::default()
        };
        banner_zone::Entity::insert(row).exec_without_returning(&self.db).await.unwrap();
    }
}

/// The password of all users in tests, new in every run.
pub static PASSWORD: LazyLock<String> =
    LazyLock::new(reoxide_server::admin::passwords::random_token);

impl World {
    /// A user who can log in, linked to one account.
    pub async fn user(&self, account_id: i64, username: &str, permissions: &[Permission]) -> i64 {
        static HASH: tokio::sync::OnceCell<String> = tokio::sync::OnceCell::const_new();
        let hash = HASH
            .get_or_init(async || reoxide_server::admin::passwords::hash(&PASSWORD).await.unwrap());
        let user = user::ActiveModel {
            username: Set(username.into()),
            name: Set(username.into()),
            email: Set(format!("{username}@example.com")),
            password_hash: Set(Some(hash.await.clone())),
            default_account_id: Set(Some(account_id)),
            ..Default::default()
        };
        let user = user.insert(&self.db).await.unwrap();
        self.link_user(user.id, account_id, permissions).await;
        user.id
    }

    pub async fn link_user(&self, user_id: i64, account_id: i64, permissions: &[Permission]) {
        let link = account_user::ActiveModel {
            account_id: Set(account_id),
            user_id: Set(user_id),
            permissions: Set(Permissions(permissions.to_vec())),
            linked_at: Set(chrono::Utc::now()),
        };
        link.insert(&self.db).await.unwrap();
    }
}

pub fn password_of(username: &str) -> serde_json::Value {
    serde_json::json!({ "username": username, "password": PASSWORD.as_str() })
}

/// Somebody using the admin API.
pub struct Client {
    pub http: reqwest::Client,
    url: String,
}

/// Status and body of an answer.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: serde_json::Value,
}

impl Answer {
    /// The body, if the request worked.
    #[track_caller]
    pub fn ok(self) -> serde_json::Value {
        assert!(self.status < 300, "{self:?}");
        self.body
    }

    #[track_caller]
    pub fn fails(self, status: u16) -> serde_json::Value {
        assert_eq!(self.status, status, "{self:?}");
        self.body
    }
}

impl Client {
    pub fn new(server: &Server) -> Self {
        Self::with_headers(server, &[])
    }

    pub fn with_headers(server: &Server, more: &[(&'static str, &str)]) -> Self {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-requested-with", "test".parse().unwrap());
        for (name, value) in more {
            headers.insert(*name, value.parse().unwrap());
        }
        let http = reqwest::Client::builder().cookie_store(true).default_headers(headers);
        Self { http: http.build().unwrap(), url: format!("{}/api", server.url) }
    }

    pub async fn login(server: &Server, username: &str) -> Self {
        let client = Self::new(server);
        client.log_in(server, username).await;
        client
    }

    /// Returns the session.
    pub async fn log_in(&self, server: &Server, username: &str) -> serde_json::Value {
        let half = self.post("/session", password_of(username)).await.ok();
        self.second_half(server, &half).await
    }

    /// Finishes a login with an authenticator app, which is set up the first time. Returns the
    /// session.
    pub async fn second_half(
        &self,
        server: &Server,
        half: &serde_json::Value,
    ) -> serde_json::Value {
        let username = half["username"].as_str().unwrap().to_owned();
        if half["is_new"] == true {
            let app = self.post("/session/new-factor/app", serde_json::json!({})).await.ok();
            let key = app["key"].as_str().unwrap().to_owned();
            let code = serde_json::json!({ "code": app_code(&key, 0) });
            server.apps.lock().insert(username, key);
            self.put("/session/new-factor/app", code).await.ok();
            return self.post("/session/new-factor", serde_json::json!({})).await.ok();
        }
        // Tests log in more often than every half a minute.
        let again = authenticator_app::ActiveModel { last_step: Set(0), ..Default::default() };
        let key = server.apps.lock()[&username].clone();
        authenticator_app::Entity::update_many().set(again).exec(&server.db).await.unwrap();
        let proof = serde_json::json!({ "kind": "app", "code": app_code(&key, 0) });
        self.post("/session/second-factor", proof).await.ok()
    }

    pub async fn send(&self, request: reqwest::RequestBuilder) -> Answer {
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let body = response.text().await.unwrap();
        Answer { status, body: serde_json::from_str(&body).unwrap_or_default() }
    }

    pub async fn get(&self, path: &str) -> Answer {
        self.send(self.http.get(format!("{}{path}", self.url))).await
    }

    pub async fn post(&self, path: &str, body: serde_json::Value) -> Answer {
        self.send(self.http.post(format!("{}{path}", self.url)).json(&body)).await
    }

    pub async fn put(&self, path: &str, body: serde_json::Value) -> Answer {
        self.send(self.http.put(format!("{}{path}", self.url)).json(&body)).await
    }

    /// Sends a form with an optional file, as for banners.
    pub async fn upload(
        &self,
        method: reqwest::Method,
        path: &str,
        form: serde_json::Value,
        file: Option<&[u8]>,
    ) -> Answer {
        let files: Vec<_> = file.map(|file| ("file", file)).into_iter().collect();
        self.upload_files(method, path, form, &files).await
    }

    pub async fn upload_files(
        &self,
        method: reqwest::Method,
        path: &str,
        form: serde_json::Value,
        files: &[(&'static str, &[u8])],
    ) -> Answer {
        let mut parts = reqwest::multipart::Form::new().text("form", form.to_string());
        for (name, file) in files {
            let file = reqwest::multipart::Part::bytes(file.to_vec()).file_name("upload");
            parts = parts.part(*name, file);
        }
        self.send(self.http.request(method, format!("{}{path}", self.url)).multipart(parts)).await
    }

    pub async fn delete(&self, path: &str) -> Answer {
        self.send(self.http.delete(format!("{}{path}", self.url))).await
    }

    pub async fn delete_with(&self, path: &str, body: serde_json::Value) -> Answer {
        self.send(self.http.delete(format!("{}{path}", self.url)).json(&body)).await
    }
}

pub struct Agency {
    pub manager: manager::Model,
    pub advertiser: advertiser::Model,
    pub website: website::Model,
}

/// A server on a local port, stopped at the end of the test.
pub struct Server {
    pub url: String,
    /// Where `LOG` ended when the server got its port.
    log_from: usize,
    apps: Apps,
    db: DatabaseConnection,
    stop: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl World {
    pub async fn options(&self, url: &str) -> reoxide_server::options::Options {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(flatten)]
            options: reoxide_server::options::Options,
        }
        let secret = "a secret that is only used in tests";
        let arguments = [
            "test",
            "--database-url",
            &self.database_url,
            "--redis-url",
            &self.redis_url,
            "--secret",
            secret,
            "--delivery-url",
            url,
            "--trusted-proxies",
            "127.0.0.0/8",
            "--files-url",
            "http://files.example",
            "--s3-bucket",
            "none",
        ];
        Cli::parse_from(arguments).options
    }

    /// A bucket of its own. Everybody can read the files in it, as through a CDN.
    pub async fn bucket(&self) -> Bucket {
        let (id, secret) = STORAGE_USER;
        let start = async || {
            let image = RustFS::default()
                .with_env_var("RUSTFS_ACCESS_KEY", id)
                .with_env_var("RUSTFS_SECRET_KEY", secret);
            image.start().await.unwrap()
        };
        let container = self.containers.storage.get_or_init(start).await;
        let name = self.database_url.rsplit('/').next().unwrap().replace('_', "-");
        let put = async |path: &str, body: &str| {
            let (url, user) = (format!("http://127.0.0.1:9000/{path}"), format!("{id}:{secret}"));
            let curl = ["curl", "-sf", "--aws-sigv4", "aws:amz:us-east-1:s3", "--user", &user];
            let request = ["-X", "PUT", "--data", body, &url];
            let command = ExecCommand::new(curl.into_iter().chain(request));
            let mut done = container.exec(command).await.unwrap();
            let output = done.stdout_to_vec().await.unwrap();
            let output = String::from_utf8_lossy(&output);
            assert_eq!(done.exit_code().await.unwrap(), Some(0), "{path}: {output}");
        };
        put(&name, "").await;
        let policy = serde_json::json!({ "Version": "2012-10-17", "Statement": [{
            "Effect": "Allow", "Principal": { "AWS": ["*"] }, "Action": ["s3:GetObject"],
            "Resource": [format!("arn:aws:s3:::{name}/*")],
        }] });
        put(&format!("{name}?policy"), &policy.to_string()).await;
        let port = container.get_host_port_ipv4(9000).await.unwrap();
        Bucket { name, port }
    }

    /// The server does maintenance a few seconds after its start. Tests about what happens until
    /// then must not depend on how fast they are.
    pub async fn postpone_maintenance(&self) {
        let now = chrono::Utc::now();
        let run = maintenance_run::ActiveModel {
            kind: Set(MaintenanceKind::Priority),
            started_at: Set(now),
            ended_at: Set(Some(now)),
            updated_to: Set(Some(now + chrono::Duration::days(1))),
            ..Default::default()
        };
        run.insert(&self.db).await.unwrap();
    }

    /// Starts a server with what is in the database now.
    pub async fn serve(&self) -> Server {
        self.serve_with(|_| {}).await
    }

    pub async fn serve_with(
        &self,
        change: impl FnOnce(&mut reoxide_server::options::Options),
    ) -> Server {
        // Once it is due, maintenance changes statistics and campaigns at a moment no test chooses.
        // Tests about it run it themselves.
        self.postpone_maintenance().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log_from = LOG.lock().len();
        let mut options = self.options(&url).await;
        change(&mut options);
        let stop = tokio_util::sync::CancellationToken::new();
        let task = tokio::spawn(reoxide_server::http::serve_on(listener, options, stop.clone()));
        let (apps, db) = (self.apps.clone(), self.db.clone());
        let server = Server { url, log_from, apps, db, stop, task };
        while reqwest::get(format!("{}/healthz/liveness", server.url)).await.is_err() {
            assert!(!server.task.is_finished(), "the server did not start");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        server
    }
}

pub struct Bucket {
    name: String,
    port: u16,
}

impl Bucket {
    pub fn use_it(&self, options: &mut reoxide_server::options::Options) {
        // Another host than that of the server.
        options.files_url = format!("http://localhost:{}/{}", self.port, self.name);
        options.storage = self.options();
    }

    pub fn options(&self) -> reoxide_server::storage::StorageOptions {
        let (id, secret) = STORAGE_USER;
        reoxide_server::storage::StorageOptions {
            s3_bucket: self.name.clone(),
            s3_endpoint: Some(format!("http://127.0.0.1:{}", self.port)),
            s3_access_key_id: Some(id.into()),
            s3_secret_access_key: Some(secret.into()),
        }
    }
}

impl Server {
    /// What has been logged since this server started. A server that had the same port before,
    /// and so the same address, had stopped by then.
    pub fn log(&self) -> String {
        LOG.lock()[self.log_from..].to_owned()
    }

    pub async fn get(&self, client: &reqwest::Client, path: &str) -> reqwest::Response {
        client.get(format!("{}{path}", self.url)).send().await.unwrap()
    }

    /// Stops the server and moves everything it has counted to Postgres.
    pub async fn stop(self, world: &World) {
        self.stop.cancel();
        self.task.await.unwrap().unwrap();
        reoxide_server::counter::drain(&mut world.redis.clone(), &world.db).await.unwrap();
    }
}

/// A browser that keeps cookies and does not follow redirects by itself.
pub fn browser() -> reqwest::Client {
    let no_redirects = reqwest::redirect::Policy::none();
    reqwest::Client::builder().cookie_store(true).redirect(no_redirects).build().unwrap()
}

/// Waits for a change to reach delivery. The limit only keeps a test that fails from hanging, so it
/// leaves room for slow machines, as with coverage on CI.
pub async fn eventually<T>(mut probe: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(found) = probe().await {
            return found;
        }
        assert!(tokio::time::Instant::now() < deadline, "it did not happen in time");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// How many connections to the database of the test wait for a lock.
pub async fn waiting_for_locks(world: &World) -> i64 {
    use sea_orm::sea_query::{Asterisk, Expr, ExprTrait, Func, Query};
    let query = Query::select()
        .expr_as(Func::count(Expr::col(Asterisk)), "waiting")
        .from("pg_stat_activity")
        .and_where(Expr::col("wait_event_type").eq("Lock"))
        .and_where(Expr::col("datname").eq(Func::cust("current_database")))
        .to_owned();
    let row = world.db.query_one(&query).await.unwrap().unwrap();
    row.try_get("", "waiting").unwrap()
}
