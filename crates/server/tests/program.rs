//! The program as people run it: its commands, what it refuses, and a start and a clean stop.

mod common;

use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::time::Duration;

use common::{PASSWORD, World, run};
use reoxide_entity::enums::AccountKind;
use reoxide_entity::{advertiser, authenticator_app, user};
use reoxide_migration::{Migrator, MigratorTrait};
use reoxide_server::admin::passwords;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};

/// What the environment of whoever runs the tests may set for the program.
const SETTINGS: [&str; 25] = [
    "DATABASE_URL",
    "DATABASE_PASSWORD",
    "REDIS_URL",
    "REDIS_PASSWORD",
    "LISTEN",
    "SECRET",
    "DELIVERY_URL",
    "ADMIN_URL",
    "FILES_URL",
    "S3_BUCKET",
    "AWS_ENDPOINT_URL",
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "TRUSTED_PROXIES",
    "GEOIP_DATABASES",
    "MAXMIND_ACCOUNT_ID",
    "MAXMIND_LICENSE_KEY",
    "MAXMIND_URL",
    "SMTP_URL",
    "SMTP_PASSWORD",
    "SMTP_FROM",
    "STORE_INTERVAL",
    "ROLES",
    "ADMIN_PASSWORD",
    "RUST_LOG",
];

const SECRET: &str = "a secret that is only used in tests";

/// The program in a folder without a `.env` file, and with nothing set in the environment.
fn program(folder: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_reoxide-server"));
    command.current_dir(folder).env("NO_COLOR", "1").kill_on_drop(true);
    for name in SETTINGS {
        command.env_remove(name);
    }
    command
}

/// What a command printed, and how it ended.
async fn finish(command: &mut Command) -> (Option<i32>, String, String) {
    typed(command, "").await
}

/// Runs the program with what somebody types in.
async fn typed(command: &mut Command, input: &str) -> (Option<i32>, String, String) {
    let streams = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = streams.spawn().unwrap();
    let mut keyboard = child.stdin.take().unwrap();
    keyboard.write_all(input.as_bytes()).await.unwrap();
    drop(keyboard);
    let output = child.wait_with_output().await.unwrap();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    (output.status.code(), text(output.stdout), text(output.stderr))
}

/// The options that `serve` and `sample` need, apart from the storage and the secret.
fn server_options<'a>(world: &'a World, files_url: &'a str) -> [&'a str; 10] {
    [
        "--database-url",
        &world.database_url,
        "--redis-url",
        &world.redis_url,
        "--listen",
        "127.0.0.1:0",
        "--delivery-url",
        "http://127.0.0.1",
        "--files-url",
        files_url,
    ]
}

/// A program that keeps running, and what it has printed so far.
struct Running {
    child: Child,
    output: Arc<parking_lot::Mutex<String>>,
}

impl Running {
    fn start(command: &mut Command) -> Self {
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let output = Arc::new(parking_lot::Mutex::new(String::new()));
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let printed = output.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let mut printed = printed.lock();
                printed.push_str(&line);
                printed.push('\n');
            }
        });
        Self { child, output }
    }

    /// The address in the line with the message, once it is printed.
    async fn address(&self, message: &str) -> String {
        for _ in 0..1200 {
            let found =
                self.output.lock().lines().find(|line| line.contains(message)).map(|line| {
                    let (_, address) = line.split_once("address=").expect("an address");
                    address.trim().to_owned()
                });
            if let Some(address) = found {
                return address;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("not printed: {message}\n{}", self.output.lock());
    }

    /// Sends a signal, such as `-TERM`, and waits for the end.
    async fn stop(mut self, signal: &str) -> ExitStatus {
        let process = self.child.id().unwrap().to_string();
        let sent = Command::new("kill").args([signal, &process]).status().await.unwrap();
        assert!(sent.success());
        let ended = tokio::time::timeout(Duration::from_secs(60), self.child.wait()).await;
        ended.expect("it stops").unwrap()
    }
}

#[test]
fn the_help_names_every_command() {
    run(async |_| {
        let folder = tempfile::tempdir().unwrap();
        let (code, help, _) = finish(program(folder.path()).arg("--help")).await;
        assert_eq!(code, Some(0));
        let expected = "Ad server\n\n\
            Usage: reoxide-server <COMMAND>\n\n\
            Commands:\n  \
            serve                Run the server\n  \
            sample               Add a sample campaign and website once, and serve a page with \
            its ads. For trying the server\n  \
            migrate              Bring the database schema up to date\n  \
            create-admin         Create an administrator. Takes the password from \
            ADMIN_PASSWORD, or asks for it\n  \
            reset-second-factor  Forget somebody's passkeys, authenticator app and recovery \
            codes. They set up new ones at the next login\n  \
            healthcheck          Fail unless the server or sample page on this computer \
            answers. For a container's health check\n  \
            help                 Print this message or the help of the given subcommand(s)\n\n\
            Options:\n  \
            -h, --help     Print help\n  \
            -V, --version  Print version\n";
        assert_eq!(help, expected);
        let (code, version, _) = finish(program(folder.path()).arg("--version")).await;
        assert_eq!(code, Some(0));
        let expected = option_env!("REOXIDE_VERSION").unwrap_or("development");
        assert_eq!(version, format!("reoxide-server {expected}\n"));
    });
}

#[test]
fn options_that_cannot_work_are_refused() {
    run(async |world| {
        let folder = tempfile::tempdir().unwrap();
        let (code, _, error) = finish(program(folder.path()).arg("serve")).await;
        assert_eq!(code, Some(2));
        assert!(error.contains("required arguments were not provided"), "{error}");
        assert!(error.contains("--database-url <DATABASE_URL>"), "{error}");

        let mut short = program(folder.path());
        short.arg("serve").args(server_options(&world, "http://files.example"));
        short.args(["--s3-bucket", "none", "--secret", "too short"]);
        let (code, _, error) = finish(&mut short).await;
        assert_eq!(code, Some(2));
        let expected = "invalid value 'too short' for '--secret <SECRET>': needs at least 32 \
                        characters";
        assert!(error.contains(expected), "{error}");

        // Only noticed once the server starts.
        let mut same_host = program(folder.path());
        same_host.arg("serve").args(server_options(&world, "http://127.0.0.1/files"));
        same_host.args(["--s3-bucket", "none", "--secret", SECRET]);
        let (code, _, error) = finish(&mut same_host).await;
        assert_eq!(code, Some(1));
        let expected =
            "Error: FILES_URL needs another host than the admin, as uploaded ads contain scripts\n";
        assert_eq!(error, expected);
    });
}

#[test]
fn migrate_brings_the_database_up_to_date() {
    run(async |world| {
        Migrator::down(&world.db, Some(1)).await.unwrap();
        let pending = Migrator::get_pending_migrations(&world.db).await.unwrap();
        assert_eq!(pending.len(), 1);
        let folder = tempfile::tempdir().unwrap();
        let mut migrate = program(folder.path());
        // The password by itself, as a secret is best given.
        let address = world.database_url.replacen(":postgres@", "@", 1);
        migrate.arg("migrate").env("DATABASE_URL", address).env("DATABASE_PASSWORD", "postgres");
        let (code, _, error) = finish(&mut migrate).await;
        assert_eq!(code, Some(0), "{error}");
        let pending = Migrator::get_pending_migrations(&world.db).await.unwrap();
        assert_eq!(pending.len(), 0);
    });
}

async fn can_log_in(world: &World, username: &str, password: &str) -> bool {
    let user = user::Entity::find().filter(user::Column::Username.eq(username));
    let user = user.one(&world.db).await.unwrap().unwrap();
    passwords::verify(password, user.password_hash.as_deref()).await.unwrap()
}

#[test]
fn administrators_get_the_password_that_was_chosen_or_typed_in() {
    run(async |world| {
        let folder = tempfile::tempdir().unwrap();
        let mut chosen = program(folder.path());
        chosen.args(["create-admin", "--username", "root", "--email", "root@example.com"]);
        chosen.env("DATABASE_URL", &world.database_url).env("ADMIN_PASSWORD", PASSWORD.as_str());
        let (code, printed, error) = finish(&mut chosen).await;
        assert_eq!((code, printed.as_str()), (Some(0), ""), "{error}");
        assert!(can_log_in(&world, "root", PASSWORD.as_str()).await);

        // Typed in twice, and never shown, as logs may keep what a program writes.
        let create = |username: &str| {
            let mut command = program(folder.path());
            let email = format!("{username}@example.com");
            command.args(["create-admin", "--database-url", &world.database_url]);
            command.args(["--username", username, "--email", &email]).env("ADMIN_PASSWORD", "");
            command
        };
        let twice = format!("{0}\n{0}\n", *PASSWORD);
        let (code, printed, error) = typed(&mut create("second"), &twice).await;
        assert_eq!((code, printed.as_str()), (Some(0), ""), "{error}");
        assert!(!error.contains(PASSWORD.as_str()), "{error}");
        assert!(can_log_in(&world, "second", &PASSWORD).await);

        // Without the same password twice, nobody is added.
        let (code, _, error) =
            typed(&mut create("third"), &format!("{0}\n{0}!\n", *PASSWORD)).await;
        assert_eq!(code, Some(1), "{error}");
        assert!(error.contains("the passwords differ"), "{error}");
        let (code, _, error) = finish(&mut create("fourth")).await;
        assert_eq!(code, Some(1), "{error}");
        assert!(error.contains("ADMIN_PASSWORD"), "{error}");
        let added = user::Entity::find().filter(user::Column::Username.is_in(["third", "fourth"]));
        assert_eq!(added.count(&world.db).await.unwrap(), 0);
    });
}

#[test]
fn a_forgotten_second_factor_is_set_up_again() {
    run(async |world| {
        let admin = world.account(AccountKind::Admin, "Administrator").await;
        let root = world.user(admin, "root", &[]).await;
        let app = authenticator_app::ActiveModel {
            user_id: Set(root),
            secret: Set(vec![7; 20]),
            last_step: Set(0),
            created_at: Set(chrono::Utc::now()),
        };
        app.insert(&world.db).await.unwrap();
        let folder = tempfile::tempdir().unwrap();
        let reset = |username: &str| {
            let mut command = program(folder.path());
            command.args(["reset-second-factor", "--username", username]);
            command.env("DATABASE_URL", &world.database_url);
            command
        };
        let (code, _, error) = finish(&mut reset("ROOT")).await;
        assert_eq!(code, Some(0), "{error}");
        assert_eq!(authenticator_app::Entity::find().count(&world.db).await.unwrap(), 0);
        let (code, _, error) = finish(&mut reset("nobody")).await;
        assert_eq!((code, error.as_str()), (Some(1), "Error: there is no user nobody\n"));
    });
}

#[tokio::test]
async fn the_health_check_fails_when_the_server_does_not_answer_well() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let failing = axum::Router::new().route(
        "/healthz/liveness",
        axum::routing::get(async || axum::http::StatusCode::SERVICE_UNAVAILABLE),
    );
    tokio::spawn(axum::serve(listener, failing).into_future());
    let folder = tempfile::tempdir().unwrap();
    let (code, _, error) =
        finish(program(folder.path()).args(["healthcheck", "--listen", &address])).await;
    assert_eq!(code, Some(1));
    assert!(error.contains("503 Service Unavailable"), "{error}");
}

#[test]
fn the_server_starts_and_stops_cleanly() {
    run(async |world| {
        world.postpone_maintenance().await;
        let folder = tempfile::tempdir().unwrap();
        let mut serve = program(folder.path());
        serve.arg("serve").args(server_options(&world, "http://files.example"));
        serve.args(["--s3-bucket", "none", "--secret", SECRET]);
        let running = Running::start(&mut serve);
        let address = running.address("ready").await;
        let alive = reqwest::get(format!("http://{address}/healthz/liveness")).await.unwrap();
        assert_eq!(alive.text().await.unwrap(), "ok");
        let (code, _, error) =
            finish(program(folder.path()).args(["healthcheck", "--listen", &address])).await;
        assert_eq!(code, Some(0), "{error}");
        let status = running.stop("-TERM").await;
        assert!(status.success(), "{status}");
    });
}

#[test]
fn the_sample_page_starts_and_stops_cleanly() {
    run(async |world| {
        // The sample goes to the manager that is there.
        let agency = world.agency().await;
        let bucket = world.bucket().await;
        let mut options = world.options("http://127.0.0.1").await;
        bucket.use_it(&mut options);
        let storage = bucket.options();
        let folder = tempfile::tempdir().unwrap();
        let mut sample = program(folder.path());
        sample.arg("sample").args(server_options(&world, &options.files_url));
        sample.args(["--s3-bucket", &storage.s3_bucket, "--secret", SECRET]);
        sample.args(["--s3-endpoint", storage.s3_endpoint.as_deref().unwrap()]);
        sample.args(["--s3-access-key-id", storage.s3_access_key_id.as_deref().unwrap()]);
        let secret = storage.s3_secret_access_key.as_deref().unwrap();
        sample.args(["--s3-secret-access-key", secret]).env("RUST_LOG", "info");
        let running = Running::start(&mut sample);
        let address = running.address("the sample page is ready").await;
        let page = reqwest::get(format!("http://{address}/")).await.unwrap().text().await.unwrap();
        assert!(page.contains("<h1>Sample page</h1>"), "{page}");
        for zone in ["<h2>Leaderboard</h2>", "<h2>Medium rectangle</h2>"] {
            assert!(page.contains(zone), "{page}");
        }
        let (code, _, error) =
            finish(program(folder.path()).args(["healthcheck", "--listen", &address])).await;
        assert_eq!(code, Some(0), "{error}");
        let status = running.stop("-INT").await;
        assert!(status.success(), "{status}");
        let sample =
            advertiser::Entity::find().filter(advertiser::Column::Name.eq("Sample advertiser"));
        let sample = sample.one(&world.db).await.unwrap().unwrap();
        assert_eq!(sample.manager_id, agency.manager.id);
    });
}

#[test]
fn a_request_that_does_not_end_does_not_keep_the_server_from_stopping() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    run(async |world| {
        world.postpone_maintenance().await;
        let server = world.serve().await;
        // A login whose body never comes. The admin waits ten minutes for it.
        let address = server.url.trim_start_matches("http://");
        let mut login = tokio::net::TcpStream::connect(address).await.unwrap();
        let head = "POST /api/session HTTP/1.1\r\nHost: localhost\r\n\
                    Content-Type: application/json\r\nX-Requested-With: test\r\n\
                    Content-Length: 100\r\nExpect: 100-continue\r\n\r\n";
        login.write_all(head.as_bytes()).await.unwrap();
        // Sent once the server reads the body.
        let mut answer = [0; 25];
        login.read_exact(&mut answer).await.unwrap();
        assert_eq!(&answer, b"HTTP/1.1 100 Continue\r\n\r\n");
        login.write_all(b"{\"username\":").await.unwrap();

        let stopped = tokio::time::timeout(Duration::from_secs(30), server.stop(&world)).await;
        stopped.expect("it stops without the request");
        assert!(common::LOG.lock().contains("requests that are still open are cut off"));
    });
}
