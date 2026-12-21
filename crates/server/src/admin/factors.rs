//! The second factor: passkeys, an authenticator app, and recovery codes for when they are lost.

use std::collections::HashSet;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::header::USER_AGENT;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use qrcode::QrCode;
use qrcode::render::svg;
use redis::AsyncCommands;
use reoxide_entity::{authenticator_app, passkey, recovery_code, user};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseTransaction, DbErr,
    EntityTrait, IntoActiveModel, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
    TransactionTrait,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use totp_rs::{Builder, Totp};
use ts_rs::TS;
use url::Url;
use validator::Validate;
use webauthn_rs::prelude::{
    AuthenticationResult, DiscoverableAuthentication, Passkey, PasskeyAuthentication,
    PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse, Webauthn, WebauthnBuilder, WebauthnError,
};

use super::access::Actor;
use super::error::{Error, Valid};
use super::passwords::digest;
use super::session::{self, CurrentPassword};
use super::trimmed;
use crate::app::App;
use crate::delivery::client::{self, Hints};

const RECOVERY_CODES: usize = 10;
/// Without letters and digits that look like others.
const RECOVERY_ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
/// Browsers give up after five minutes.
const CHALLENGE_SECONDS: u64 = 5 * 60;
/// Somebody may have to install an app first.
const APP_SECONDS: u64 = 15 * 60;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/me/second-factor", get(show))
        .route("/me/passkeys/options", post(passkey_options))
        .route("/me/passkeys", post(add_passkey))
        .route("/me/passkeys/{id}", put(rename_passkey).delete(remove_passkey))
        .route("/me/app", post(offer_new_app).put(replace_app).delete(remove_app))
        .route("/me/recovery-codes", post(renew_recovery_codes))
}

/// Passkeys belong to the host of the admin. Browsers offer them with HTTPS or on this computer, and
/// never for an IP address.
pub struct Passkeys {
    webauthn: Webauthn,
    pub host: String,
}

impl Passkeys {
    pub fn at(address: &str) -> Option<Self> {
        let url = Url::parse(address).ok()?;
        let host = url.domain()?.to_owned();
        let is_local = host == "localhost" || host.ends_with(".localhost");
        if url.scheme() != "https" && !is_local {
            return None;
        }
        // The development server of the admin has a port of its own.
        let webauthn = WebauthnBuilder::new(&host, &url).ok()?.allow_any_port(is_local).build();
        Some(Self { webauthn: webauthn.ok()?, host })
    }
}

fn passkeys(app: &App) -> Result<&Passkeys, Error> {
    app.passkeys.as_ref().ok_or_else(|| Error::refused("Passkeys need HTTPS and a host name"))
}

fn not_accepted(error: &WebauthnError) -> Error {
    tracing::info!(%error, "passkey refused");
    Error::refused("The passkey was not accepted")
}

/// Keeps what a browser was asked, until it answers or takes too long. `holder` is the session, or
/// the half of one, that has to answer.
async fn ask<T: Serialize>(
    app: &App,
    holder: &str,
    question: &T,
    seconds: u64,
) -> Result<(), Error> {
    let question = serde_json::to_string(question).expect("plain data");
    Ok(app
        .redis
        .clone()
        .set_ex::<_, _, ()>(format!("question:{holder}"), question, seconds)
        .await?)
}

/// What a browser was asked. It can answer once.
async fn asked<T: DeserializeOwned>(app: &App, holder: &str) -> Result<T, Error> {
    let question: Option<String> = app.redis.clone().get_del(format!("question:{holder}")).await?;
    question
        .and_then(|question| serde_json::from_str(&question).ok())
        .ok_or_else(|| Error::refused("This took too long. Please try again"))
}

// What a user has

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Factors {
    pub passkeys: u64,
    pub has_app: bool,
}

impl Factors {
    pub async fn of(db: &impl ConnectionTrait, user_id: i64) -> Result<Self, DbErr> {
        let passkeys = passkey::Entity::find().filter(passkey::Column::UserId.eq(user_id));
        let app = authenticator_app::Entity::find_by_id(user_id);
        Ok(Self { passkeys: passkeys.count(db).await?, has_app: app.count(db).await? > 0 })
    }

    pub fn exist(self) -> bool {
        self.passkeys > 0 || self.has_app
    }
}

/// Those of the users who have a second factor.
pub async fn users_with_one(
    db: &impl ConnectionTrait,
    users: &[i64],
) -> Result<HashSet<i64>, DbErr> {
    let passkeys: Vec<i64> = passkey::Entity::find()
        .select_only()
        .column(passkey::Column::UserId)
        .filter(passkey::Column::UserId.is_in(users.iter().copied()))
        .into_tuple()
        .all(db)
        .await?;
    let apps: Vec<i64> = authenticator_app::Entity::find()
        .select_only()
        .column(authenticator_app::Column::UserId)
        .filter(authenticator_app::Column::UserId.is_in(users.iter().copied()))
        .into_tuple()
        .all(db)
        .await?;
    Ok(passkeys.into_iter().chain(apps).collect())
}

async fn stored_passkeys(db: &impl ConnectionTrait, user_id: i64) -> Result<Vec<Passkey>, Error> {
    let rows = passkey::Entity::find().filter(passkey::Column::UserId.eq(user_id)).all(db).await?;
    rows.into_iter().map(|row| parse(row.credential)).collect()
}

fn parse(credential: Value) -> Result<Passkey, Error> {
    serde_json::from_value(credential).map_err(|error| Error::Internal(error.into()))
}

// Changes. All of them end the other sessions of the user.

/// Changes of one user wait for each other, or the last two factors could go at once.
async fn lock(db: &DatabaseTransaction, user_id: i64) -> Result<user::Model, Error> {
    let user = user::Entity::find_by_id(user_id).lock_exclusive().one(db).await?;
    user.ok_or(Error::Unauthenticated)
}

/// The user who makes a change. If their session has ended while they waited, so has the right to it.
async fn lock_own(db: &DatabaseTransaction, actor: &Actor) -> Result<user::Model, Error> {
    let user = lock(db, actor.user.id).await?;
    let is_same = session::mark(&user) == session::mark(&actor.user);
    if is_same { Ok(user) } else { Err(Error::Unauthenticated) }
}

/// Sessions know the version, so those from before are over.
async fn count_change(db: &DatabaseTransaction, user: user::Model) -> Result<user::Model, DbErr> {
    let version = user.factors_version + 1;
    let mut row = user.into_active_model();
    row.factors_version = Set(version);
    row.update(db).await
}

/// A factor that has proven to work.
pub enum Factor {
    Passkey { name: String, passkey: Box<Passkey> },
    App { secret: Vec<u8>, step: i64 },
}

async fn add(db: &DatabaseTransaction, user_id: i64, factor: Factor) -> Result<(), DbErr> {
    match factor {
        Factor::Passkey { name, passkey } => {
            let row = passkey::ActiveModel {
                user_id: Set(user_id),
                credential_id: Set(passkey.cred_id().to_vec()),
                name: Set(name),
                credential: Set(serde_json::to_value(&passkey).expect("plain data")),
                ..Default::default()
            };
            row.insert(db).await?;
        }
        Factor::App { secret, step } => {
            use authenticator_app::Column;
            let row = authenticator_app::ActiveModel {
                user_id: Set(user_id),
                secret: Set(secret),
                last_step: Set(step),
                created_at: Set(Utc::now()),
            };
            let replace = OnConflict::column(Column::UserId)
                .update_columns([Column::Secret, Column::LastStep, Column::CreatedAt])
                .to_owned();
            authenticator_app::Entity::insert(row)
                .on_conflict(replace)
                .exec_without_returning(db)
                .await?;
        }
    }
    Ok(())
}

/// Sets up the first factor of somebody who has given the password only, and recovery codes.
pub async fn add_first(
    app: &App,
    user: &user::Model,
    factor: Factor,
) -> Result<(user::Model, Vec<String>), Error> {
    let db = app.db.begin().await?;
    let locked = lock(&db, user.id).await?;
    // Somebody else who knows the password may have been faster. From now on it is not enough.
    if Factors::of(&db, user.id).await?.exist() || session::mark(&locked) != session::mark(user) {
        return Err(Error::LoginExpired);
    }
    add(&db, user.id, factor).await?;
    let codes = replace_recovery_codes(&db, user.id).await?;
    let user = count_change(&db, locked).await?;
    db.commit().await?;
    Ok((user, codes))
}

/// Forgets everything, so that the user sets up a second factor at the next login.
pub async fn reset(db: &DatabaseTransaction, user_id: i64) -> Result<(), Error> {
    let user = lock(db, user_id).await?;
    passkey::Entity::delete_many().filter(passkey::Column::UserId.eq(user_id)).exec(db).await?;
    authenticator_app::Entity::delete_by_id(user_id).exec(db).await?;
    recovery_code::Entity::delete_many()
        .filter(recovery_code::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    count_change(db, user).await?;
    Ok(())
}

// Recovery codes

/// 80 random bits, which nobody can guess, in groups that are easy to copy by hand.
fn recovery_code() -> String {
    let bytes: [u8; 16] = rand::random();
    let letters = bytes.map(|byte| char::from(RECOVERY_ALPHABET[usize::from(byte % 32)]));
    letters.chunks(4).map(String::from_iter).collect::<Vec<_>>().join("-")
}

fn recovery_digest(code: &str) -> String {
    let letters = code.chars().filter(char::is_ascii_alphanumeric);
    digest(&letters.collect::<String>().to_ascii_lowercase())
}

async fn replace_recovery_codes(
    db: &DatabaseTransaction,
    user_id: i64,
) -> Result<Vec<String>, DbErr> {
    recovery_code::Entity::delete_many()
        .filter(recovery_code::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| recovery_code()).collect();
    let rows = codes.iter().map(|code| recovery_code::ActiveModel {
        user_id: Set(user_id),
        digest: Set(recovery_digest(code)),
    });
    recovery_code::Entity::insert_many(rows).exec_without_returning(db).await?;
    Ok(codes)
}

/// Whether this is one of the user's codes, which is used up then.
pub async fn use_recovery_code(app: &App, user_id: i64, code: &str) -> Result<bool, Error> {
    let given = recovery_digest(code);
    let codes = recovery_code::Entity::find()
        .filter(recovery_code::Column::UserId.eq(user_id))
        .all(&app.db)
        .await?;
    let mut found = None;
    for row in codes {
        if bool::from(row.digest.as_bytes().ct_eq(given.as_bytes())) {
            found = Some(row.digest);
        }
    }
    let Some(digest) = found else { return Ok(false) };
    // Of two requests with the same code, one deletes it.
    let used = recovery_code::Entity::delete_by_id((user_id, digest)).exec(&app.db).await?;
    Ok(used.rows_affected == 1)
}

// Authenticator app

/// What an authenticator app needs to know.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AppSetUp {
    /// For apps that cannot scan.
    pub key: String,
    /// The QR code, as SVG.
    pub qr: String,
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct Code {
    #[validate(length(min = 1, max = 64))]
    pub code: String,
}

/// Whom a secret was encrypted for.
fn context(user_id: i64) -> String {
    format!("authenticator app of user {user_id}")
}

fn totp(app: &App, user: &user::Model, secret: Vec<u8>) -> anyhow::Result<Totp> {
    let settings = &app.snapshot.load().settings;
    // Colons separate the two in the address that apps read.
    let issuer = settings.interface.name().replace(':', " ");
    let totp = Builder::new()
        .with_secret(secret)
        .with_account_name(user.username.replace(':', " "))
        .with_issuer(Some(issuer));
    Ok(totp.build()?)
}

/// The time step a code is for. Codes of the one before and after are taken as well, as clocks
/// differ.
fn step_of(totp: &Totp, code: &str) -> Option<i64> {
    let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    totp.check_current(&digits).and_then(|step| i64::try_from(step).ok())
}

#[derive(Serialize, Deserialize)]
struct OfferedApp {
    secret: Vec<u8>,
}

fn app_holder(holder: &str) -> String {
    format!("app:{holder}")
}

pub async fn offer_app(app: &App, holder: &str, user: &user::Model) -> Result<AppSetUp, Error> {
    let secret: [u8; 20] = rand::random();
    let totp = totp(app, user, secret.to_vec())?;
    let qr = QrCode::new(totp.to_url().map_err(anyhow::Error::from)?)
        .map_err(|error| anyhow::anyhow!("no QR code: {error}"))?
        .render::<svg::Color>()
        .min_dimensions(200, 200)
        .build();
    let offered = OfferedApp { secret: app.vault.seal(&context(user.id), &secret) };
    ask(app, &app_holder(holder), &offered, APP_SECONDS).await?;
    Ok(AppSetUp { key: totp.secret().to_base32(), qr })
}

/// The app has the right secret if it knows a code.
pub async fn confirm_app(
    app: &App,
    holder: &str,
    user: &user::Model,
    code: &str,
) -> Result<Factor, Error> {
    let holder = app_holder(holder);
    let offered: OfferedApp = asked(app, &holder).await?;
    let secret = app.vault.open(&context(user.id), &offered.secret).ok_or(Error::LoginExpired)?;
    let Some(step) = step_of(&totp(app, user, secret)?, code) else {
        // Nobody has to scan again after a typing mistake.
        ask(app, &holder, &offered, APP_SECONDS).await?;
        return Err(Error::field("code", "The code is wrong"));
    };
    Ok(Factor::App { secret: offered.secret, step })
}

/// Whether the user's app shows this code. Each code works once.
pub async fn use_app_code(app: &App, user: &user::Model, code: &str) -> Result<bool, Error> {
    use authenticator_app::Column;
    let Some(row) = authenticator_app::Entity::find_by_id(user.id).one(&app.db).await? else {
        return Ok(false);
    };
    let Some(secret) = app.vault.open(&context(user.id), &row.secret) else {
        tracing::error!(user = user.id, "SECRET has changed, so the authenticator app is useless");
        return Ok(false);
    };
    let Some(step) = step_of(&totp(app, user, secret)?, code) else { return Ok(false) };
    // Of two requests with the same code, one finds an earlier step.
    let used = authenticator_app::Entity::update_many()
        .col_expr(Column::LastStep, Expr::value(step))
        .filter(Column::UserId.eq(user.id))
        .filter(Column::LastStep.lt(step))
        .exec(&app.db)
        .await?;
    Ok(used.rows_affected == 1)
}

// Passkeys

/// A passkey as the browser hands it over, and what to call it.
#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewPasskey {
    /// Named after the browser if empty.
    #[serde(default, deserialize_with = "trimmed")]
    pub name: String,
    #[ts(type = "unknown")]
    pub credential: RegisterPublicKeyCredential,
}

/// What a browser needs to create a passkey.
pub async fn offer_passkey(app: &App, holder: &str, user: &user::Model) -> Result<Value, Error> {
    let passkeys = passkeys(app)?;
    let known = stored_passkeys(&app.db, user.id).await?;
    let known = known.iter().map(|passkey| passkey.cred_id().clone()).collect();
    let full_name = if user.name.is_empty() { &user.username } else { &user.name };
    let (options, state) = passkeys
        .webauthn
        .start_passkey_registration(user.handle, &user.username, full_name, Some(known))
        .map_err(anyhow::Error::from)?;
    ask(app, holder, &state, CHALLENGE_SECONDS).await?;
    let mut options = serde_json::to_value(options).expect("plain data");
    // Only passkeys that authenticators find by themselves work without a username.
    let selection = &mut options["publicKey"]["authenticatorSelection"];
    selection["residentKey"] = json!("required");
    selection["requireResidentKey"] = json!(true);
    options["publicKey"]["rp"]["name"] = json!(app.snapshot.load().settings.interface.name());
    Ok(options)
}

pub async fn confirm_passkey(
    app: &App,
    holder: &str,
    headers: &HeaderMap,
    new: NewPasskey,
) -> Result<Factor, Error> {
    let state: PasskeyRegistration = asked(app, holder).await?;
    let passkey = passkeys(app)?.webauthn.finish_passkey_registration(&new.credential, &state);
    let passkey = Box::new(passkey.map_err(|error| not_accepted(&error))?);
    let name = if new.name.is_empty() { browser(headers) } else { name(&new.name)? };
    Ok(Factor::Passkey { name, passkey })
}

/// Such as "Firefox on Linux".
fn browser(headers: &HeaderMap) -> String {
    let agent = headers.get(USER_AGENT).and_then(|agent| agent.to_str().ok()).unwrap_or_default();
    let client = client::detect(agent, Hints::default());
    if client.browser.is_empty() || client.os.is_empty() {
        return "Passkey".into();
    }
    format!("{} on {}", client.browser, client.os)
}

fn name(name: &str) -> Result<String, Error> {
    if name.is_empty() {
        return Err(Error::field("name", "Required"));
    }
    if name.chars().count() > 100 {
        return Err(Error::field("name", "At most 100 characters"));
    }
    Ok(name.to_owned())
}

/// Asks for one of the user's passkeys, after the password.
pub async fn request_passkey(
    app: &App,
    holder: &str,
    user: &user::Model,
) -> Result<RequestChallengeResponse, Error> {
    let known = stored_passkeys(&app.db, user.id).await?;
    if known.is_empty() {
        return Err(Error::refused("There is no passkey"));
    }
    let started = passkeys(app)?.webauthn.start_passkey_authentication(&known);
    let (options, state) = started.map_err(anyhow::Error::from)?;
    ask(app, holder, &state, CHALLENGE_SECONDS).await?;
    Ok(options)
}

pub async fn use_passkey(
    app: &App,
    holder: &str,
    user: &user::Model,
    credential: &PublicKeyCredential,
) -> Result<(), Error> {
    let state: PasskeyAuthentication = asked(app, holder).await?;
    let result = passkeys(app)?.webauthn.finish_passkey_authentication(credential, &state);
    let result = result.map_err(|error| not_accepted(&error))?;
    let row = passkey::Entity::find()
        .filter(passkey::Column::UserId.eq(user.id))
        .filter(passkey::Column::CredentialId.eq(result.cred_id().to_vec()))
        .one(&app.db)
        .await?;
    // It may have been removed in the meantime.
    remember_use(app, row.ok_or(Error::LoginExpired)?, &result).await
}

/// Asks for any passkey of this host. The authenticator knows whose it is.
pub async fn request_any_passkey(
    app: &App,
    holder: &str,
) -> Result<RequestChallengeResponse, Error> {
    let started = passkeys(app)?.webauthn.start_discoverable_authentication();
    let (mut options, state) = started.map_err(anyhow::Error::from)?;
    // Somebody has clicked a button, so this is not a suggestion in a text field.
    options.mediation = None;
    ask(app, holder, &state, CHALLENGE_SECONDS).await?;
    Ok(options)
}

/// The user a passkey belongs to.
pub async fn use_any_passkey(
    app: &App,
    holder: &str,
    credential: &PublicKeyCredential,
) -> Result<user::Model, Error> {
    let state: DiscoverableAuthentication = asked(app, holder).await?;
    let webauthn = &passkeys(app)?.webauthn;
    let (handle, id) = webauthn
        .identify_discoverable_authentication(credential)
        .map_err(|error| not_accepted(&error))?;
    let found = passkey::Entity::find()
        .filter(passkey::Column::CredentialId.eq(id.to_vec()))
        .find_also_related(user::Entity)
        .one(&app.db)
        .await?;
    let Some((row, Some(user))) = found
        .filter(|(_, user)| user.as_ref().is_some_and(|user| user.handle == handle && user.active))
    else {
        return Err(Error::refused("The passkey was not accepted"));
    };
    let key = parse(row.credential.clone())?;
    let result = webauthn
        .finish_discoverable_authentication_v2(credential, state, &key)
        .map_err(|error| not_accepted(&error))?;
    remember_use(app, row, &result).await?;
    Ok(user)
}

/// Keeps the counter of the authenticator, which shows whether somebody has copied it.
async fn remember_use(
    app: &App,
    row: passkey::Model,
    result: &AuthenticationResult,
) -> Result<(), Error> {
    let mut key = parse(row.credential.clone())?;
    let mut row = row.into_active_model();
    // The row was found by the id of the passkey, so this is its own result. The row is written
    // anyway, so it does not matter whether anything has changed.
    key.update_credential(result);
    row.credential = Set(serde_json::to_value(&key).expect("plain data"));
    row.last_used_at = Set(Some(Utc::now()));
    row.update(&app.db).await?;
    Ok(())
}

// The page in the preferences

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SecondFactor {
    pub passkeys: Vec<OwnPasskey>,
    pub app_since: Option<DateTime<Utc>>,
    pub recovery_codes: u64,
    /// Where passkeys work. Nowhere without HTTPS or a host name.
    pub passkey_host: Option<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct OwnPasskey {
    pub id: i64,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

pub fn passkey_host(app: &App) -> Option<String> {
    app.passkeys.as_ref().map(|passkeys| passkeys.host.clone())
}

async fn show(State(app): State<Arc<App>>, actor: Actor) -> Result<Json<SecondFactor>, Error> {
    let id = actor.user.id;
    let passkeys = passkey::Entity::find()
        .filter(passkey::Column::UserId.eq(id))
        .order_by_asc(passkey::Column::Id)
        .all(&app.db)
        .await?;
    let item = |row: passkey::Model| OwnPasskey {
        id: row.id,
        name: row.name,
        created_at: row.created_at,
        last_used_at: row.last_used_at,
    };
    let own_app = authenticator_app::Entity::find_by_id(id).one(&app.db).await?;
    let codes = recovery_code::Entity::find().filter(recovery_code::Column::UserId.eq(id));
    Ok(Json(SecondFactor {
        passkeys: passkeys.into_iter().map(item).collect(),
        app_since: own_app.map(|own_app| own_app.created_at),
        recovery_codes: codes.count(&app.db).await?,
        passkey_host: passkey_host(&app),
    }))
}

/// Keeps the session that made a change, while all others of the user end.
async fn keep_session(app: &App, actor: &Actor, user: &user::Model) -> Result<(), Error> {
    session::store(app, &actor.session, user, actor.account.id).await
}

async fn add_another(app: &App, actor: &Actor, factor: Factor) -> Result<StatusCode, Error> {
    let db = app.db.begin().await?;
    let user = lock_own(&db, actor).await?;
    add(&db, user.id, factor).await?;
    let user = count_change(&db, user).await?;
    db.commit().await?;
    keep_session(app, actor, &user).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn passkey_options(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(form): Json<CurrentPassword>,
) -> Result<Json<Value>, Error> {
    session::confirm(&app, &actor, &form.current_password).await?;
    Ok(Json(offer_passkey(&app, actor.session.key(), &actor.user).await?))
}

async fn add_passkey(
    State(app): State<Arc<App>>,
    actor: Actor,
    headers: HeaderMap,
    Json(new): Json<NewPasskey>,
) -> Result<StatusCode, Error> {
    let factor = confirm_passkey(&app, actor.session.key(), &headers, new).await?;
    add_another(&app, &actor, factor).await
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct PasskeyName {
    #[serde(deserialize_with = "trimmed")]
    pub name: String,
    pub current_password: String,
}

async fn own_passkey(
    db: &impl ConnectionTrait,
    actor: &Actor,
    id: i64,
) -> Result<passkey::Model, Error> {
    let row = passkey::Entity::find_by_id(id).one(db).await?;
    row.filter(|row| row.user_id == actor.user.id).ok_or(Error::NotFound)
}

async fn rename_passkey(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(form): Json<PasskeyName>,
) -> Result<StatusCode, Error> {
    session::confirm(&app, &actor, &form.current_password).await?;
    let mut row = own_passkey(&app.db, &actor, id).await?.into_active_model();
    row.name = Set(name(&form.name)?);
    row.update(&app.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Refuses to leave somebody without a factor they can use here.
async fn check_rest(app: &App, db: &DatabaseTransaction, user_id: i64) -> Result<(), Error> {
    let left = Factors::of(db, user_id).await?;
    if left.has_app || (left.passkeys > 0 && app.passkeys.is_some()) {
        return Ok(());
    }
    Err(Error::refused("The last second factor cannot be removed"))
}

async fn remove_passkey(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(form): Json<CurrentPassword>,
) -> Result<StatusCode, Error> {
    session::confirm(&app, &actor, &form.current_password).await?;
    let db = app.db.begin().await?;
    let user = lock_own(&db, &actor).await?;
    let row = own_passkey(&db, &actor, id).await?;
    passkey::Entity::delete_by_id(row.id).exec(&db).await?;
    check_rest(&app, &db, user.id).await?;
    let user = count_change(&db, user).await?;
    db.commit().await?;
    keep_session(&app, &actor, &user).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn offer_new_app(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(form): Json<CurrentPassword>,
) -> Result<Json<AppSetUp>, Error> {
    session::confirm(&app, &actor, &form.current_password).await?;
    Ok(Json(offer_app(&app, actor.session.key(), &actor.user).await?))
}

async fn replace_app(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(form): Valid<Code>,
) -> Result<StatusCode, Error> {
    let factor = confirm_app(&app, actor.session.key(), &actor.user, &form.code).await?;
    add_another(&app, &actor, factor).await
}

async fn remove_app(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(form): Json<CurrentPassword>,
) -> Result<StatusCode, Error> {
    session::confirm(&app, &actor, &form.current_password).await?;
    let db = app.db.begin().await?;
    let user = lock_own(&db, &actor).await?;
    authenticator_app::Entity::delete_by_id(user.id).exec(&db).await?;
    check_rest(&app, &db, user.id).await?;
    let user = count_change(&db, user).await?;
    db.commit().await?;
    keep_session(&app, &actor, &user).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct RecoveryCodes {
    /// Nobody can see them again.
    pub codes: Vec<String>,
}

async fn renew_recovery_codes(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(form): Json<CurrentPassword>,
) -> Result<Json<RecoveryCodes>, Error> {
    session::confirm(&app, &actor, &form.current_password).await?;
    let db = app.db.begin().await?;
    let user = lock_own(&db, &actor).await?;
    let codes = replace_recovery_codes(&db, user.id).await?;
    let user = count_change(&db, user).await?;
    db.commit().await?;
    keep_session(&app, &actor, &user).await?;
    Ok(Json(RecoveryCodes { codes }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    #[test]
    fn passkeys_need_a_host_name_and_a_safe_connection() {
        let host = |address: &str| Passkeys::at(address).map(|passkeys| passkeys.host);
        assert_eq!(host("https://admin.example/ads").as_deref(), Some("admin.example"));
        assert_eq!(host("http://localhost:8090").as_deref(), Some("localhost"));
        assert_eq!(host("http://ads.localhost").as_deref(), Some("ads.localhost"));
        for address in [
            "http://admin.example",
            "https://192.0.2.1",
            "http://127.0.0.1:8090",
            "https://[2001:db8::1]",
            "http://localhost.example",
        ] {
            assert_eq!(host(address), None, "{address}");
        }
    }

    #[test]
    fn recovery_codes_are_long_and_forgive_how_they_are_typed() {
        let code = recovery_code();
        assert_eq!((code.len(), code.split('-').count()), (19, 4), "{code}");
        assert_ne!(code, recovery_code());
        let typed = format!(" {} ", code.to_uppercase().replace('-', " "));
        assert_eq!(recovery_digest(&typed), recovery_digest(&code));
        assert_ne!(recovery_digest("abcd"), recovery_digest(&code));
    }

    #[test]
    fn passkeys_are_named_after_the_browser() {
        let named = |agent: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(USER_AGENT, agent.parse().unwrap());
            browser(&headers)
        };
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like \
                   Gecko) Chrome/143.0.0.0 Safari/537.36";
        assert_eq!(named(mac), "Chrome on macOS");
        assert_eq!(named("curl"), "Passkey");
        let crawler = "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)";
        assert_eq!(named(crawler), "Passkey", "a browser without a system");
    }

    #[tokio::test]
    async fn names_of_passkeys_are_short_but_not_empty() {
        let problem = async |wanted: &str| {
            let response = super::name(wanted).unwrap_err().into_response();
            let body = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            serde_json::from_slice::<Value>(&body).unwrap()["fields"]["name"].clone()
        };
        assert_eq!(problem("").await, "Required");
        assert_eq!(problem(&"ä".repeat(101)).await, "At most 100 characters");
        assert_eq!(super::name(&"ä".repeat(100)).unwrap(), "ä".repeat(100));
    }
}
