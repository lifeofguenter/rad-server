//! The first start: somebody creates the first administrator in the browser. This is what is left of
//! Revive's installer without PHP, a form for the database and configuration files: its system
//! check, and the step that ends in `OA_Upgrade::putAdmin`.
//!
//! Anybody can reach a public server, so the page needs a code that only whoever runs the server can
//! read in its log. It closes for good with the first administrator.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use chrono_tz::Tz;
use redis::AsyncCommands;
use sea_orm::TransactionTrait;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::Validate;

use super::accounts::{self, Administrator};
use super::error::{Error, Valid};
use super::login::{self, Network};
use super::passwords::{self, digest, random_token};
use super::{timezones, trimmed};
use crate::app::App;

/// Restarting the server makes a new code.
const CODE_SECONDS: u64 = 24 * 3600;
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

pub fn router() -> Router<Arc<App>> {
    Router::new().route("/setup/{code}", get(check).post(set_up))
}

/// Whether there is no administrator yet.
pub async fn is_needed(app: &App) -> Result<bool, Error> {
    // The last administrator cannot be removed.
    if app.has_administrator.load(Ordering::Relaxed) {
        return Ok(false);
    }
    let exists = accounts::has_administrator(&app.db).await?;
    app.has_administrator.store(exists, Ordering::Relaxed);
    Ok(!exists)
}

/// Any of several servers may get the request, so all of them know the codes.
fn key(code: &str) -> String {
    format!("setup:{}", digest(code))
}

/// Tells whoever can read the log where to create the first administrator.
pub async fn announce(app: &App) -> Result<(), Error> {
    if !is_needed(app).await? {
        return Ok(());
    }
    let code = random_token();
    app.redis.clone().set_ex::<_, _, ()>(key(&code), 1, CODE_SECONDS).await?;
    let link = format!("{}/setup/{code}", app.options.admin_address());
    // A warning, or it would be missing in logs without informational messages.
    tracing::warn!("create the first administrator at {link}");
    Ok(())
}

/// Refuses everybody without a code, and everybody once there is an administrator.
async fn check_code(app: &App, network: &str, code: &str) -> Result<(), Error> {
    let name = format!("setup:{network}");
    login::attempt(app, &name).await?;
    let is_known: bool = app.redis.clone().exists(key(code)).await?;
    if !is_known || !is_needed(app).await? {
        return Err(Error::refused("This link is no longer valid"));
    }
    login::forget_attempts(app, &name).await
}

/// What does not work, if anything.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SystemCheck {
    pub postgres: Option<String>,
    pub redis: Option<String>,
    pub storage: Option<String>,
    pub password_min_length: usize,
    pub timezones: Vec<&'static str>,
}

async fn problem<T>(work: impl Future<Output = anyhow::Result<T>>) -> Option<String> {
    match tokio::time::timeout(CHECK_TIMEOUT, work).await {
        Ok(Ok(_)) => None,
        Ok(Err(error)) => Some(format!("{error:#}")),
        Err(_) => Some("No answer".into()),
    }
}

async fn check(
    State(app): State<Arc<App>>,
    Network(network): Network,
    Path(code): Path<String>,
) -> Result<Json<SystemCheck>, Error> {
    check_code(&app, &network, &code).await?;
    let mut redis = app.redis.clone();
    let (postgres, redis, storage) = tokio::join!(
        problem(async { Ok(app.db.ping().await?) }),
        problem(async { Ok(redis.ping::<String>().await?) }),
        problem(app.storage.check()),
    );
    Ok(Json(SystemCheck {
        postgres,
        redis,
        storage,
        password_min_length: app.snapshot.load().settings.security.password_min_length,
        timezones: chrono_tz::TZ_VARIANTS.iter().map(|timezone| timezone.name()).collect(),
    }))
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct FirstAdministrator {
    #[serde(deserialize_with = "trimmed")]
    #[validate(custom(function = "accounts::username"))]
    pub username: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(email, length(max = 254))]
    pub email: String,
    pub password: String,
    pub timezone: String,
}

async fn set_up(
    State(app): State<Arc<App>>,
    Network(network): Network,
    Path(code): Path<String>,
    Valid(form): Valid<FirstAdministrator>,
) -> Result<Response, Error> {
    check_code(&app, &network, &code).await?;
    passwords::check_length(&app, &form.password)?;
    let timezone: Tz =
        form.timezone.parse().map_err(|_| Error::field("timezone", "Unknown timezone"))?;
    let new = Administrator {
        username: &form.username,
        email: &form.email,
        password_hash: passwords::hash(&form.password).await?,
    };
    let db = app.db.begin().await?;
    // Whoever is second waits here, and finds an administrator then.
    accounts::lock_administrators(&db).await?;
    if accounts::has_administrator(&db).await? {
        return Err(Error::refused("This link is no longer valid"));
    }
    let (user, account_id) = accounts::add_administrator(&db, new).await?;
    // Chosen for the administrator account, like in Revive, so everybody starts with it.
    timezones::store(&db, account_id, timezone).await?;
    db.commit().await?;
    app.redis.clone().del::<_, ()>(key(&code)).await?;
    app.publish_change().await;
    login::begin(&app, &user).await
}
