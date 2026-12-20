//! Logging in. A passkey is a whole login, as it asks for a finger, a face or a PIN itself. A password
//! is half of one: then comes a second factor, or setting one up. The half is kept apart from
//! sessions, under another cookie, so that it can never be taken for one.

use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts, Path, State};
use axum::http::header::SET_COOKIE;
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use cookie::time;
use redis::AsyncCommands;
use reoxide_entity::user;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;
use validator::Validate;
use webauthn_rs::prelude::{PublicKeyCredential, RequestChallengeResponse};

use super::error::{Error, Valid};
use super::factors::{self, AppSetUp, Code, Factor, Factors, NewPasskey, RecoveryCodes};
use super::passwords::{self, Reason, digest, random_token};
use super::session::{self, HALF};
use super::setup;
use super::timezones::BrowserTimezone;
use crate::app::App;
use crate::delivery::visitor::client_ip;

/// Long enough to install an app and scan a code.
const HALF_SECONDS: i64 = 15 * 60;
const ATTEMPT_WINDOW: i64 = 15 * 60;
const ATTEMPTS_PER_USER: i64 = 10;
const ATTEMPTS_PER_ADDRESS: i64 = 50;
/// Passkeys cannot be guessed. This only keeps Redis from filling up.
const PASSKEYS_PER_ADDRESS: i64 = 300;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/start", get(start))
        .route("/session", get(session::show).post(log_in).delete(session::log_out))
        .route("/session/passkey", post(request_any_passkey).put(log_in_with_passkey))
        .route("/session/second-factor", post(finish_login))
        .route("/session/second-factor/passkey", post(request_passkey))
        .route("/session/new-factor", post(finish_first_login))
        .route("/session/new-factor/app", post(offer_app).put(set_up_app))
        .route("/session/new-factor/passkey", post(offer_passkey).put(set_up_passkey))
        .route("/password-links", post(forgot_password))
        .route("/password-links/{token}", get(password_link).put(set_password))
}

// Limits

/// Counts an attempt and returns how many there were in the current window.
pub async fn attempts(app: &App, name: &str) -> Result<i64, Error> {
    let key = format!("login:{name}");
    // Both at once, as a count without an end would lock people out for good.
    let mut count = redis::pipe();
    count.atomic().incr(&key, 1).cmd("EXPIRE").arg(&key).arg(ATTEMPT_WINDOW).arg("NX").ignore();
    let (count,): (i64,) = count.query_async(&mut app.redis.clone()).await?;
    Ok(count)
}

/// Counts an attempt to guess something about one user, from wherever it comes.
pub async fn attempt(app: &App, name: &str) -> Result<(), Error> {
    if attempts(app, name).await? > ATTEMPTS_PER_USER {
        Err(Error::TooManyAttempts)
    } else {
        Ok(())
    }
}

pub async fn forget_attempts(app: &App, name: &str) -> Result<(), Error> {
    Ok(app.redis.clone().del::<_, ()>(format!("login:{name}")).await?)
}

/// Many people can share an address, and only those who fail are suspicious.
async fn forgive(app: &App, name: &str) -> Result<(), Error> {
    Ok(app.redis.clone().decr::<_, _, ()>(format!("login:{name}"), 1).await?)
}

/// The addresses that count as one. With IPv6, everybody has a whole network of them.
fn network(ip: IpAddr) -> String {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => {
            let [a, b, c, d, ..] = ip.segments();
            format!("{}/64", Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0))
        }
    }
}

/// Where a request comes from, for limits.
pub struct Network(pub String);

impl FromRequestParts<Arc<App>> for Network {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Error> {
        let peer = ConnectInfo::<SocketAddr>::from_request_parts(parts, app).await;
        let ConnectInfo(peer) = peer.map_err(anyhow::Error::from)?;
        let trusted = &app.options.trusted_proxies;
        Ok(Self(network(client_ip(&parts.headers, peer.ip(), trusted))))
    }
}

// The first half

/// What the login page has to know before anybody is known.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Start {
    /// Whether the first administrator is still missing.
    pub needs_setup: bool,
    /// Where passkeys work. Nowhere without HTTPS or a host name.
    pub passkey_host: Option<String>,
}

async fn start(State(app): State<Arc<App>>) -> Result<Json<Start>, Error> {
    let needs_setup = setup::is_needed(&app).await?;
    Ok(Json(Start { needs_setup, passkey_host: factors::passkey_host(&app) }))
}

/// Somebody whose password was right.
#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    user_id: i64,
    /// Changes with the password and the second factor, which ends all logins that have begun.
    mark: String,
    /// Whether the second factor was set up just now, so that only the recovery codes are left to
    /// write down.
    is_set_up: bool,
}

/// Half a login. Good for nothing but the second half.
struct Half {
    user: user::Model,
    key: String,
    is_set_up: bool,
}

fn half_key(token: &str) -> String {
    format!("half-login:{}", digest(token))
}

impl FromRequestParts<Arc<App>> for Half {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Error> {
        let token = session::token(app, &parts.headers, HALF).ok_or(Error::LoginExpired)?;
        let key = half_key(&token);
        let stored: Option<String> = app.redis.clone().get(&key).await?;
        let stored = stored.and_then(|stored| serde_json::from_str::<Stored>(&stored).ok());
        let stored = stored.ok_or(Error::LoginExpired)?;
        let user = user::Entity::find_by_id(stored.user_id).one(&app.db).await?;
        let user = user.filter(|user| user.active && session::mark(user) == stored.mark);
        let user = user.ok_or(Error::LoginExpired)?;
        Ok(Self { user, key, is_set_up: stored.is_set_up })
    }
}

/// What is left to do after the password.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SecondHalf {
    pub username: String,
    /// The user has to set up a second factor first.
    pub is_new: bool,
    pub has_passkey: bool,
    pub has_app: bool,
    pub passkey_host: Option<String>,
}

async fn store(app: &App, key: &str, user: &user::Model, is_set_up: bool) -> Result<(), Error> {
    let stored = Stored { user_id: user.id, mark: session::mark(user), is_set_up };
    let stored = serde_json::to_string(&stored).expect("plain data");
    Ok(app.redis.clone().set_ex::<_, _, ()>(key, stored, HALF_SECONDS as u64).await?)
}

/// Lets somebody whose password is right go on with the second factor.
pub async fn begin(app: &App, user: &user::Model) -> Result<Response, Error> {
    let factors = Factors::of(&app.db, user.id).await?;
    let token = random_token();
    store(app, &half_key(&token), user, false).await?;
    let half = SecondHalf {
        username: user.username.clone(),
        is_new: !factors.exist(),
        has_passkey: factors.passkeys > 0,
        has_app: factors.has_app,
        passkey_host: factors::passkey_host(app),
    };
    let age = time::Duration::seconds(HALF_SECONDS);
    let cookie = session::set_cookie(app, HALF, &token, Some(age));
    Ok(([(SET_COOKIE, cookie)], Json(half)).into_response())
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct Login {
    #[validate(length(min = 1, max = 64))]
    pub username: String,
    #[validate(length(min = 1, max = 1024))]
    pub password: String,
}

async fn log_in(
    State(app): State<Arc<App>>,
    Network(network): Network,
    Valid(login): Valid<Login>,
) -> Result<Response, Error> {
    let username = login.username.trim().to_lowercase();
    let by_user = format!("{}:{network}", digest(&username));
    if attempts(&app, &network).await? > ATTEMPTS_PER_ADDRESS
        || attempts(&app, &by_user).await? > ATTEMPTS_PER_USER
    {
        return Err(Error::TooManyAttempts);
    }
    let user = user::Entity::find()
        .filter(super::equals_ignoring_case(user::Column::Username, &username))
        .one(&app.db)
        .await?;
    let hash = user.as_ref().and_then(|user| user.password_hash.as_deref());
    let is_right = passwords::verify(&login.password, hash).await?;
    let Some(user) = user.filter(|user| is_right && user.active) else {
        return Err(Error::field("password", "The username or password is wrong"));
    };
    forget_attempts(&app, &by_user).await?;
    forgive(&app, &network).await?;
    begin(&app, &user).await
}

// The second half

/// Starts the session, and ends the half that led to it.
async fn finish(app: &App, half: Half, browser: BrowserTimezone) -> Result<Response, Error> {
    // Of two requests for the same login, one gets the session.
    if app.redis.clone().del::<_, i64>(&half.key).await? == 0 {
        return Err(Error::LoginExpired);
    }
    open(app, half.user, browser).await
}

async fn open(app: &App, user: user::Model, browser: BrowserTimezone) -> Result<Response, Error> {
    let (cookie, current) = session::open(app, user, browser).await?;
    let no_half = session::set_cookie(app, HALF, "", Some(time::Duration::ZERO));
    let cookies = AppendHeaders([(SET_COOKIE, cookie), (SET_COOKIE, no_half)]);
    Ok((cookies, Json(current)).into_response())
}

async fn request_passkey(
    State(app): State<Arc<App>>,
    half: Half,
) -> Result<Json<RequestChallengeResponse>, Error> {
    Ok(Json(factors::request_passkey(&app, &half.key, &half.user).await?))
}

#[derive(Debug, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum Proof {
    Passkey {
        #[ts(type = "unknown")]
        credential: Box<PublicKeyCredential>,
    },
    App {
        code: String,
    },
    RecoveryCode {
        code: String,
    },
}

async fn finish_login(
    State(app): State<Arc<App>>,
    half: Half,
    browser: BrowserTimezone,
    Json(proof): Json<Proof>,
) -> Result<Response, Error> {
    let by_user = format!("second-factor:{}", half.user.id);
    let is_right = match &proof {
        Proof::Passkey { credential } => {
            factors::use_passkey(&app, &half.key, &half.user, credential).await?;
            true
        }
        // Unlike passkeys, codes can be guessed, and whoever tries knows the password already.
        Proof::App { code } => {
            attempt(&app, &by_user).await?;
            factors::use_app_code(&app, &half.user, code).await?
        }
        Proof::RecoveryCode { code } => {
            attempt(&app, &by_user).await?;
            factors::use_recovery_code(&app, half.user.id, code).await?
        }
    };
    if !is_right {
        return Err(Error::field("code", "The code is wrong"));
    }
    forget_attempts(&app, &by_user).await?;
    finish(&app, half, browser).await
}

// The first second factor

/// Whoever only knows the password must not be able to add another factor to the one there is.
async fn check_is_new(app: &App, half: &Half) -> Result<(), Error> {
    let exist = Factors::of(&app.db, half.user.id).await?.exist();
    if exist { Err(Error::Forbidden) } else { Ok(()) }
}

async fn offer_app(State(app): State<Arc<App>>, half: Half) -> Result<Json<AppSetUp>, Error> {
    check_is_new(&app, &half).await?;
    Ok(Json(factors::offer_app(&app, &half.key, &half.user).await?))
}

async fn set_up_app(
    State(app): State<Arc<App>>,
    half: Half,
    Valid(form): Valid<Code>,
) -> Result<Json<RecoveryCodes>, Error> {
    check_is_new(&app, &half).await?;
    let factor = factors::confirm_app(&app, &half.key, &half.user, &form.code).await?;
    set_up(&app, half, factor).await
}

async fn offer_passkey(State(app): State<Arc<App>>, half: Half) -> Result<Json<Value>, Error> {
    check_is_new(&app, &half).await?;
    Ok(Json(factors::offer_passkey(&app, &half.key, &half.user).await?))
}

async fn set_up_passkey(
    State(app): State<Arc<App>>,
    half: Half,
    headers: HeaderMap,
    Json(new): Json<NewPasskey>,
) -> Result<Json<RecoveryCodes>, Error> {
    check_is_new(&app, &half).await?;
    let factor = factors::confirm_passkey(&app, &half.key, &headers, new).await?;
    set_up(&app, half, factor).await
}

async fn set_up(app: &App, half: Half, factor: Factor) -> Result<Json<RecoveryCodes>, Error> {
    let (user, codes) = factors::add_first(app, &half.user, factor).await?;
    store(app, &half.key, &user, true).await?;
    Ok(Json(RecoveryCodes { codes }))
}

/// Once somebody has written down the recovery codes. With a session before that, the page with the
/// codes could be gone too early.
async fn finish_first_login(
    State(app): State<Arc<App>>,
    half: Half,
    browser: BrowserTimezone,
) -> Result<Response, Error> {
    if !half.is_set_up {
        return Err(Error::Forbidden);
    }
    finish(&app, half, browser).await
}

// Passkeys without a username

fn passkey_key(token: &str) -> String {
    format!("any:{}", digest(token))
}

async fn request_any_passkey(
    State(app): State<Arc<App>>,
    Network(network): Network,
) -> Result<Response, Error> {
    if attempts(&app, &format!("passkey:{network}")).await? > PASSKEYS_PER_ADDRESS {
        return Err(Error::TooManyAttempts);
    }
    let token = random_token();
    let options = factors::request_any_passkey(&app, &passkey_key(&token)).await?;
    let age = time::Duration::seconds(HALF_SECONDS);
    let cookie = session::set_cookie(&app, HALF, &token, Some(age));
    Ok(([(SET_COOKIE, cookie)], Json(options)).into_response())
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PasskeyLogin {
    #[ts(type = "unknown")]
    pub credential: PublicKeyCredential,
}

async fn log_in_with_passkey(
    State(app): State<Arc<App>>,
    Network(network): Network,
    headers: HeaderMap,
    browser: BrowserTimezone,
    Json(login): Json<PasskeyLogin>,
) -> Result<Response, Error> {
    let token = session::token(&app, &headers, HALF).ok_or(Error::LoginExpired)?;
    let user = factors::use_any_passkey(&app, &passkey_key(&token), &login.credential).await?;
    forgive(&app, &format!("passkey:{network}")).await?;
    open(&app, user, browser).await
}

// Links to set a password

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct ForgottenPassword {
    #[validate(email)]
    pub email: String,
}

/// Gives the same answer whether there is such a user or not.
async fn forgot_password(
    State(app): State<Arc<App>>,
    Network(network): Network,
    Valid(request): Valid<ForgottenPassword>,
) -> Result<StatusCode, Error> {
    attempt(&app, &format!("reset:{network}")).await?;
    let users = user::Entity::find()
        .filter(super::equals_ignoring_case(user::Column::Email, request.email.trim()))
        .filter(user::Column::Active.eq(true))
        .all(&app.db)
        .await?;
    tokio::spawn(async move {
        for user in users {
            if let Ok(Some(_)) | Err(_) = passwords::send_link(&app, &user, Reason::Forgotten).await
            {
                tracing::error!(user = user.id, "no email could be sent to reset a password");
            }
        }
    });
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct PasswordLink {
    pub username: String,
    /// Whether this is the first password of the user.
    pub is_new: bool,
    pub min_length: usize,
}

async fn password_link(
    State(app): State<Arc<App>>,
    Path(token): Path<String>,
) -> Result<Json<PasswordLink>, Error> {
    let user = passwords::user_of_link(&app, &token).await?;
    Ok(Json(PasswordLink {
        is_new: user.password_hash.is_none(),
        username: user.username,
        min_length: app.snapshot.load().settings.security.password_min_length,
    }))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewPassword {
    pub password: String,
}

/// Sets the password, which ends all sessions. Whoever can read somebody's email still needs their
/// second factor.
async fn set_password(
    State(app): State<Arc<App>>,
    Path(token): Path<String>,
    Json(new): Json<NewPassword>,
) -> Result<Response, Error> {
    let user = passwords::user_of_link(&app, &token).await?;
    passwords::check_length(&app, &new.password)?;
    if !user.active {
        return Err(Error::Forbidden);
    }
    let mut row = user.into_active_model();
    row.password_hash = Set(Some(passwords::hash(&new.password).await?));
    let user = row.update(&app.db).await?;
    passwords::forget_link(&app, &token).await?;
    begin(&app, &user).await
}
