//! Sessions, and switching between accounts. Only a complete login opens one, see `login`.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use cookie::{Cookie, SameSite, time};
use redis::AsyncCommands;
use reoxide_entity::enums::{AccountKind, BannerKind, Permission};
use reoxide_entity::{account, account_user, manager, user};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
    QueryOrder, QuerySelect, QueryTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::Validate;

use super::access::{Actor, Scope, is_admin};
use super::error::{Error, Valid};
use super::login;
use super::passwords::{self, digest, random_token};
use super::tags::TagKind;
use super::timezones::{self, BrowserTimezone};
use crate::app::App;
use crate::delivery::geo::GeoDetail;
use crate::preferences::Preferences;

/// Browsers only accept this prefix from the host itself over HTTPS. Otherwise scripts on a
/// neighbouring host, such as ads, could put somebody into a session of their own.
const SAFE_PREFIX: &str = "__Host-";
const SESSION: &str = "reoxide_session";
/// The cookie of somebody who has not finished logging in.
pub const HALF: &str = "reoxide_login";
/// Like Revive, log out after an hour without a request.
const IDLE_SECONDS: i64 = 3600;

/// Sessions of versions without a second factor have no `mark`, so they are not read any more.
#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    user_id: i64,
    account_id: i64,
    /// Changes with the password and the second factor, which ends all other sessions.
    mark: String,
}

/// Key of the current session.
#[derive(Debug, Clone)]
pub struct Handle(String);

impl Handle {
    pub fn key(&self) -> &str {
        &self.0
    }
}

fn key(token: &str) -> String {
    format!("session:{}", digest(token))
}

pub fn mark(user: &user::Model) -> String {
    let password = user.password_hash.as_deref().unwrap_or_default();
    digest(&format!("{password}\n{}", user.factors_version))[..16].to_owned()
}

pub async fn store(
    app: &App,
    handle: &Handle,
    user: &user::Model,
    account: i64,
) -> Result<(), Error> {
    let stored = Stored { user_id: user.id, account_id: account, mark: mark(user) };
    let stored = serde_json::to_string(&stored).expect("plain data");
    app.redis.clone().set_ex::<_, _, ()>(&handle.0, stored, IDLE_SECONDS as u64).await?;
    Ok(())
}

fn is_secure(app: &App) -> bool {
    app.options.admin_address().starts_with("https:")
}

fn cookie_name(app: &App, name: &str) -> String {
    if is_secure(app) { format!("{SAFE_PREFIX}{name}") } else { name.to_owned() }
}

pub fn set_cookie(
    app: &App,
    name: &str,
    value: &str,
    max_age: Option<time::Duration>,
) -> HeaderValue {
    let mut cookie = Cookie::build((cookie_name(app, name), value))
        // The prefix does not allow any other path.
        .path("/")
        .http_only(true)
        .same_site(SameSite::Strict)
        .secure(is_secure(app))
        .build();
    cookie.set_max_age(max_age);
    HeaderValue::from_str(&cookie.to_string()).expect("tokens are hexadecimal")
}

pub fn token(app: &App, headers: &HeaderMap, name: &str) -> Option<String> {
    let name = cookie_name(app, name);
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(Cookie::split_parse)
        .filter_map(Result::ok)
        .find(|cookie| cookie.name() == name)
        .map(|cookie| cookie.value().to_owned())
}

pub async fn current(app: &App, headers: &HeaderMap) -> Result<Option<Actor>, Error> {
    let Some(token) = token(app, headers, SESSION) else { return Ok(None) };
    let handle = Handle(key(&token));
    let expiry = redis::Expiry::EX(IDLE_SECONDS as u64);
    let stored: Option<String> = app.redis.clone().get_ex(&handle.0, expiry).await?;
    let stored = stored.and_then(|stored| serde_json::from_str::<Stored>(&stored).ok());
    let Some(stored) = stored else { return Ok(None) };
    let user = user::Entity::find_by_id(stored.user_id).one(&app.db).await?;
    let user = user.filter(|user| user.active && mark(user) == stored.mark);
    let Some(user) = user else { return Ok(None) };
    Actor::load(&app.db, user, stored.account_id, handle).await
}

/// The account a user starts with: the one used last, or any other.
async fn first_account(app: &App, user: &user::Model) -> Result<i64, Error> {
    let links = account_user::Entity::find()
        .filter(account_user::Column::UserId.eq(user.id))
        .order_by_asc(account_user::Column::AccountId)
        .all(&app.db)
        .await?;
    if let Some(id) = user.default_account_id
        && (links.iter().any(|link| link.account_id == id) || is_admin(&app.db, user.id).await?)
    {
        return Ok(id);
    }
    links.first().map(|link| link.account_id).ok_or(Error::Forbidden)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Current {
    pub user: CurrentUser,
    pub account: CurrentAccount,
    /// Whether the user belongs to the administrator account.
    pub is_admin: bool,
    pub permissions: Vec<Permission>,
    pub preferences: Preferences,
    pub features: Features,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
    pub name: String,
    pub email: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CurrentAccount {
    pub id: i64,
    pub kind: AccountKind,
    pub name: String,
    /// Id of the manager, advertiser or website.
    pub entity_id: Option<i64>,
    pub has_other_accounts: bool,
}

/// Parts of the settings that decide what the interface offers.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct Features {
    pub name: String,
    pub support_url: String,
    pub conversions: bool,
    pub requests: bool,
    pub direct_selection: bool,
    pub cookies: bool,
    pub delivery_url: String,
    pub password_min_length: usize,
    pub disabled_banner_kinds: Vec<BannerKind>,
    pub disabled_tags: Vec<TagKind>,
    /// What rules can know about the place of a viewer.
    pub geo: Vec<GeoDetail>,
}

async fn describe(app: &App, actor: &Actor) -> Result<Current, Error> {
    use sea_orm::Iterable;
    let preferences = Preferences::load(&app.db, actor.account.id).await?;
    let links = account_user::Entity::find()
        .filter(account_user::Column::UserId.eq(actor.user.id))
        .limit(2)
        .all(&app.db)
        .await?;
    let settings = &app.snapshot.load().settings;
    let entity_id = match actor.scope {
        Scope::Admin => None,
        Scope::Manager { id } | Scope::Advertiser { id, .. } | Scope::Website { id, .. } => {
            Some(id)
        }
    };
    Ok(Current {
        user: CurrentUser {
            id: actor.user.id,
            username: actor.user.username.clone(),
            name: actor.user.name.clone(),
            email: actor.user.email.clone(),
        },
        account: CurrentAccount {
            id: actor.account.id,
            kind: actor.account.kind,
            name: actor.account.name.clone(),
            entity_id,
            has_other_accounts: actor.is_admin || links.len() > 1,
        },
        is_admin: actor.is_admin,
        permissions: Permission::iter().filter(|permission| actor.can(*permission)).collect(),
        preferences,
        features: Features {
            name: settings.interface.name().to_owned(),
            support_url: settings.interface.support_url.clone(),
            conversions: settings.logging.conversions,
            requests: settings.logging.requests,
            direct_selection: settings.delivery.offer_direct,
            cookies: settings.cookies.enabled,
            delivery_url: app.options.delivery_url.clone(),
            password_min_length: settings.security.password_min_length,
            disabled_banner_kinds: settings.banners.disabled_kinds.clone(),
            disabled_tags: settings.banners.disabled_tags.clone(),
            geo: app.geo.load().details(),
        },
    })
}

pub async fn show(State(app): State<Arc<App>>, actor: Actor) -> Result<Json<Current>, Error> {
    Ok(Json(describe(&app, &actor).await?))
}

/// Starts a session after a complete login.
pub async fn open(
    app: &App,
    user: user::Model,
    browser: BrowserTimezone,
) -> Result<(HeaderValue, Current), Error> {
    let account_id = first_account(app, &user).await?;
    let token = random_token();
    let handle = Handle(key(&token));
    store(app, &handle, &user, account_id).await?;
    let mut row = user.clone().into_active_model();
    row.last_login_at = Set(Some(Utc::now()));
    row.update(&app.db).await?;
    let actor = Actor::load(&app.db, user, account_id, handle).await?.ok_or(Error::Forbidden)?;
    timezones::detect(app, &actor.account, browser).await?;
    Ok((set_cookie(app, SESSION, &token, None), describe(app, &actor).await?))
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct LoggedOut {
    /// Where the manager of the account wants people to go.
    pub url: Option<String>,
}

pub async fn log_out(State(app): State<Arc<App>>, headers: HeaderMap) -> Result<Response, Error> {
    let actor = current(&app, &headers).await?;
    if let Some(token) = token(&app, &headers, SESSION) {
        app.redis.clone().del::<_, ()>(key(&token)).await?;
    }
    // Administrators have no manager.
    let manager = match actor.and_then(|actor| actor.manager_above().ok()) {
        Some(id) => manager::Entity::find_by_id(id).one(&app.db).await?,
        None => None,
    };
    let url = manager.map(|manager| manager.logout_url).filter(|url| !url.is_empty());
    let cookie = set_cookie(&app, SESSION, "", Some(time::Duration::ZERO));
    Ok(([(SET_COOKIE, cookie)], Json(LoggedOut { url })).into_response())
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct SwitchAccount {
    pub account_id: i64,
}

pub async fn switch(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(wanted): Json<SwitchAccount>,
) -> Result<Json<Current>, Error> {
    let Actor { user, session, .. } = actor;
    let actor = Actor::load(&app.db, user, wanted.account_id, session).await?;
    work_as(&app, actor.ok_or(Error::NotFound)?).await
}

/// Keeps the session in the actor's account from now on.
pub async fn work_as(app: &App, actor: Actor) -> Result<Json<Current>, Error> {
    let account_id = actor.account.id;
    store(app, &actor.session, &actor.user, account_id).await?;
    let mut row = actor.user.clone().into_active_model();
    row.default_account_id = Set(Some(account_id));
    row.update(&app.db).await?;
    Ok(Json(describe(app, &actor).await?))
}

#[derive(Debug, Deserialize)]
pub struct Search {
    #[serde(default)]
    query: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AccountChoice {
    pub id: i64,
    pub kind: AccountKind,
    pub name: String,
}

/// Accounts the user can switch to. Administrators can have thousands, so there is a search.
pub async fn accounts(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(search): Query<Search>,
) -> Result<Json<Vec<AccountChoice>>, Error> {
    let mut accounts = account::Entity::find();
    if !actor.is_admin {
        let own = account_user::Entity::find()
            .select_only()
            .column(account_user::Column::AccountId)
            .filter(account_user::Column::UserId.eq(actor.user.id))
            .into_query();
        accounts = accounts.filter(account::Column::Id.in_subquery(own));
    }
    let query = search.query.trim();
    if !query.is_empty() {
        accounts = accounts.filter(super::contains(account::Column::Name, query));
    }
    let accounts = accounts.order_by_asc(account::Column::Name).limit(200).all(&app.db).await?;
    let order = |kind| match kind {
        AccountKind::Admin => 0,
        AccountKind::Manager => 1,
        AccountKind::Advertiser => 2,
        AccountKind::Website => 3,
    };
    let mut accounts: Vec<_> = accounts
        .into_iter()
        .map(|row| AccountChoice { id: row.id, kind: row.kind, name: row.name })
        .collect();
    accounts.sort_by_key(|account| order(account.kind));
    Ok(Json(accounts))
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct OwnName {
    #[validate(length(min = 1, max = 255))]
    pub name: String,
}

pub async fn change_name(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(new): Valid<OwnName>,
) -> Result<StatusCode, Error> {
    let mut row = actor.user.into_active_model();
    row.name = Set(new.name.trim().to_owned());
    row.update(&app.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct CurrentPassword {
    pub current_password: String,
}

/// Makes sure that it is the user who changes how to log in, and not somebody at their computer.
pub async fn confirm(app: &App, actor: &Actor, password: &str) -> Result<(), Error> {
    let name = format!("confirm:{}", actor.user.id);
    login::attempt(app, &name).await?;
    if !passwords::verify(password, actor.user.password_hash.as_deref()).await? {
        return Err(Error::field("current_password", "The password is wrong"));
    }
    login::forget_attempts(app, &name).await
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct OwnEmail {
    #[validate(email, length(max = 254))]
    pub email: String,
    pub current_password: String,
}

pub async fn change_email(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(new): Valid<OwnEmail>,
) -> Result<StatusCode, Error> {
    confirm(&app, &actor, &new.current_password).await?;
    let mut row = actor.user.into_active_model();
    row.email = Set(new.email.trim().to_owned());
    row.update(&app.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct OwnPassword {
    pub password: String,
    pub current_password: String,
}

/// Ends all other sessions of the user.
pub async fn change_password(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(new): Json<OwnPassword>,
) -> Result<StatusCode, Error> {
    confirm(&app, &actor, &new.current_password).await?;
    passwords::check_length(&app, &new.password)?;
    let mut row = actor.user.into_active_model();
    row.password_hash = Set(Some(passwords::hash(&new.password).await?));
    let user = row.update(&app.db).await?;
    store(&app, &actor.session, &user, actor.account.id).await?;
    Ok(StatusCode::NO_CONTENT)
}
