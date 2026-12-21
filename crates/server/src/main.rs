use std::net::SocketAddr;

use clap::{Parser, Subcommand};
use reoxide_migration::{Migrator, MigratorTrait};
use reoxide_server::admin::accounts;
use reoxide_server::options::{DEFAULT_LISTEN, Options};
use reoxide_server::{http, sample};
use sea_orm::{Database, TransactionTrait};
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

/// A release has the version of its tag, which CI passes on when it compiles one.
const VERSION: &str = match option_env!("REOXIDE_VERSION") {
    Some(version) => version,
    None => "development",
};

#[derive(Debug, Parser)]
#[command(version = VERSION, about = "Ad server")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the server.
    Serve(Box<Options>),
    /// Add a sample campaign and website once, and serve a page with its ads. For trying the server.
    Sample(Box<Options>),
    /// Bring the database schema up to date.
    Migrate {
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: String,
    },
    /// Create an administrator. Takes the password from ADMIN_PASSWORD, or asks for it.
    CreateAdmin {
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: String,
        #[arg(long)]
        username: String,
        #[arg(long)]
        email: String,
    },
    /// Forget somebody's passkeys, authenticator app and recovery codes. They set up new ones at the
    /// next login.
    ResetSecondFactor {
        #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
        database_url: String,
        #[arg(long)]
        username: String,
    },
    /// Fail unless the server or sample page on this computer answers. For a container's health
    /// check.
    Healthcheck {
        #[arg(long, env = "LISTEN", default_value = DEFAULT_LISTEN)]
        listen: SocketAddr,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    // Otherwise every single query is logged. Slow ones are warnings, and stay.
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx::query=warn".into());
    tracing_subscriber::fmt().with_env_filter(filter).init();
    let stop = CancellationToken::new();
    match Cli::parse().command {
        Command::Serve(options) => {
            tokio::spawn(stop_on_signal(stop.clone()));
            http::serve(*options, stop).await
        }
        Command::Sample(options) => {
            tokio::spawn(stop_on_signal(stop.clone()));
            sample::serve(*options, stop).await
        }
        Command::Healthcheck { listen } => http::check_health(listen).await,
        Command::Migrate { database_url } => {
            let db = Database::connect(database_url).await?;
            Ok(Migrator::up(&db, None).await?)
        }
        Command::CreateAdmin { database_url, username, email } => {
            let db = Database::connect(database_url).await?;
            let chosen = std::env::var("ADMIN_PASSWORD").ok().filter(|value| !value.is_empty());
            let password = match chosen {
                Some(password) => password,
                None => typed_password()?,
            };
            let transaction = db.begin().await?;
            accounts::create_admin(&transaction, &username, &email, &password).await?;
            transaction.commit().await?;
            Ok(())
        }
        Command::ResetSecondFactor { database_url, username } => {
            let db = Database::connect(database_url).await?;
            accounts::reset_second_factor_of(&db, &username).await
        }
    }
}

async fn stop_on_signal(stop: CancellationToken) {
    let mut terminate = signal(SignalKind::terminate()).expect("signals are available");
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    stop.cancel();
}

/// Asks twice. Nothing is shown while it is typed, and a program may pass it in two lines.
fn typed_password() -> anyhow::Result<String> {
    let ask = |prompt: &str| {
        let from_input = rpassword::ConfigBuilder::new().input_file_path("/dev/stdin");
        let config = from_input.output_writer(std::io::stderr()).build();
        rpassword::prompt_password_with_config(prompt, config)
    };
    let password = ask("Password: ")?;
    anyhow::ensure!(!password.is_empty(), "no password: set ADMIN_PASSWORD, or type one in");
    anyhow::ensure!(ask("Again: ")? == password, "the passwords differ");
    Ok(password)
}
