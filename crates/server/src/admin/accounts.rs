//! Managers, advertisers, websites, and the users of all accounts.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, NaiveDate, Utc};
use reoxide_entity::enums::{AccountKind, ManagerStatus, Permission, Permissions};
use reoxide_entity::{account, account_user, advertiser, campaign, manager, user, website, zone};
use sea_orm::sea_query::{Func, Query};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ActiveValue::Unchanged, ColumnTrait, ConnectionTrait,
    DatabaseConnection, DbErr, DeriveIntoActiveModel, EntityTrait, IntoActiveModel, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::{Validate, ValidateEmail};

use super::access::{Actor, Owner, Scope, grantable};
use super::audit::{self, Subject};
use super::error::{Error, Valid, problem, problems_of};
use super::factors;
use super::passwords::{self, Reason};
use super::timezones::{self, BrowserTimezone};
use super::{Created, trimmed, view};
use crate::app::App;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/managers", get(managers).post(create_manager))
        .route("/managers/{id}", get(manager).put(update_manager).delete(delete_manager))
        .route("/advertisers", get(advertisers).post(create_advertiser))
        .route(
            "/advertisers/{id}",
            get(advertiser).put(update_advertiser).delete(delete_advertiser),
        )
        .route("/websites", get(websites).post(create_website))
        .route("/websites/{id}", get(website).put(update_website).delete(delete_website))
        .route("/websites/{id}/copies", post(copy_website))
        .route("/accounts/{id}/users", get(users).post(add_user))
        .route("/accounts/{id}/users/{user}", put(change_user).delete(remove_user))
        .route("/accounts/{id}/users/{user}/password-links", post(send_password_link))
        .route("/accounts/{id}/users/{user}/second-factor", delete(reset_second_factor))
        .route("/users", get(find_users))
}

pub async fn create_account(
    db: &impl ConnectionTrait,
    kind: AccountKind,
    name: &str,
) -> Result<i64, DbErr> {
    let row =
        account::ActiveModel { kind: Set(kind), name: Set(name.to_owned()), ..Default::default() };
    Ok(row.insert(db).await?.id)
}

async fn rename_account(db: &impl ConnectionTrait, id: i64, name: &str) -> Result<(), DbErr> {
    let row = account::ActiveModel {
        id: Unchanged(id),
        name: Set(name.to_owned()),
        ..Default::default()
    };
    row.update(db).await?;
    Ok(())
}

/// Takes everything that belongs to the account with it, and users without another account.
async fn delete_account(db: &impl ConnectionTrait, id: i64) -> Result<(), DbErr> {
    let users =
        account_user::Entity::find().filter(account_user::Column::AccountId.eq(id)).all(db).await?;
    account::Entity::delete_by_id(id).exec(db).await?;
    for link in users {
        delete_user_without_account(db, link.user_id).await?;
    }
    Ok(())
}

async fn delete_user_without_account(
    db: &impl ConnectionTrait,
    user_id: i64,
) -> Result<bool, DbErr> {
    let links = account_user::Entity::find().filter(account_user::Column::UserId.eq(user_id));
    if links.count(db).await? > 0 {
        return Ok(false);
    }
    user::Entity::delete_by_id(user_id).exec(db).await?;
    Ok(true)
}

// Managers

view!(ManagerView of manager::Model {
    id: i64,
    account_id: i64,
    name: String,
    status: ManagerStatus,
    contact: String,
    email: String,
    logout_url: String,
});

#[derive(Debug, Clone, Deserialize, Validate, DeriveIntoActiveModel, TS)]
#[sea_orm(active_model = "manager::ActiveModel")]
#[ts(export)]
pub struct ManagerForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    pub status: ManagerStatus,
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(max = 255))]
    pub contact: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(custom(function = "optional_email"))]
    pub email: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(custom(function = "optional_url"))]
    pub logout_url: String,
}

/// An email address, or nothing: who runs everything alone has nobody to write to.
fn optional_email(value: &str) -> Result<(), validator::ValidationError> {
    if value.is_empty() || (value.len() <= 254 && value.validate_email()) {
        return Ok(());
    }
    Err(problem("Not a valid email address"))
}

/// An `http` or `https` address, or nothing.
pub fn optional_url(value: &str) -> Result<(), validator::ValidationError> {
    if value.is_empty() || reoxide_core::signing::is_web_address(value) {
        return Ok(());
    }
    Err(problem("Must start with http:// or https://"))
}

/// Where a click may lead: to the web, an app or a phone number, or to whatever the page says in
/// a macro. What it stands for is checked when somebody clicks.
pub fn optional_destination(value: &str) -> Result<(), validator::ValidationError> {
    let is_macro = value.starts_with('{') && value.contains('}');
    if value.is_empty() || is_macro || reoxide_core::signing::is_safe_destination(value) {
        return Ok(());
    }
    Err(problem("Must be a complete address, such as https://example.com"))
}

fn manager_subject(row: &manager::Model) -> Subject {
    let owner = Owner {
        manager_id: row.id,
        manager_account: row.account_id,
        advertiser_account: None,
        website_account: None,
    };
    Subject { context: "manager", id: row.id, parent_id: None, owner }
}

async fn managers(
    State(app): State<Arc<App>>,
    actor: Actor,
) -> Result<Json<Vec<ManagerView>>, Error> {
    actor.admin()?;
    let rows = manager::Entity::find().order_by_asc(manager::Column::Name).all(&app.db).await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn find_manager(app: &App, actor: &Actor, id: i64) -> Result<manager::Model, Error> {
    actor.admin()?;
    manager::Entity::find_by_id(id).one(&app.db).await?.ok_or(Error::NotFound)
}

async fn manager(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<ManagerView>, Error> {
    Ok(Json(find_manager(&app, &actor, id).await?.into()))
}

async fn create_manager(
    State(app): State<Arc<App>>,
    actor: Actor,
    browser: BrowserTimezone,
    Valid(form): Valid<ManagerForm>,
) -> Result<Json<Created>, Error> {
    actor.admin()?;
    let db = app.db.begin().await?;
    let account_id = create_account(&db, AccountKind::Manager, &form.name).await?;
    let mut row = form.into_active_model();
    row.account_id = Set(account_id);
    let row = row.insert(&db).await?;
    audit::record(&db, &actor, manager_subject(&row), None, Some(&row)).await?;
    db.commit().await?;
    if let Some(account) = account::Entity::find_by_id(account_id).one(&app.db).await? {
        timezones::detect(&app, &account, browser).await?;
    }
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

async fn update_manager(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<ManagerForm>,
) -> Result<Json<ManagerView>, Error> {
    let before = find_manager(&app, &actor, id).await?;
    let db = app.db.begin().await?;
    let mut row = form.into_active_model();
    row.id = Unchanged(id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    rename_account(&db, row.account_id, &row.name).await?;
    audit::record(&db, &actor, manager_subject(&row), Some(&before), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    if before.status != row.status {
        app.request_priorities().await;
    }
    Ok(Json(row.into()))
}

async fn delete_manager(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    let row = find_manager(&app, &actor, id).await?;
    // What its banners were shown until now is stored while it is known whose they are.
    app.store_counts().await?;
    let db = app.db.begin().await?;
    // Their accounts are not below the manager's account, so they do not go with it.
    let advertisers =
        advertiser::Entity::find().filter(advertiser::Column::ManagerId.eq(id)).all(&db).await?;
    let websites =
        website::Entity::find().filter(website::Column::ManagerId.eq(id)).all(&db).await?;
    let below = advertisers.iter().map(|row| row.account_id);
    for account_id in below.chain(websites.iter().map(|row| row.account_id)) {
        delete_account(&db, account_id).await?;
    }
    audit::record(&db, &actor, manager_subject(&row), Some(&row), None).await?;
    delete_account(&db, row.account_id).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

// Advertisers

view!(AdvertiserView of advertiser::Model {
    id: i64,
    account_id: i64,
    name: String,
    contact: String,
    email: String,
    report: bool,
    report_interval: i32,
    report_last_date: Option<NaiveDate>,
    report_status_changes: bool,
    one_campaign_per_page: bool,
    comments: String,
});

#[derive(Debug, Clone, Deserialize, Validate, DeriveIntoActiveModel, TS)]
#[sea_orm(active_model = "advertiser::ActiveModel")]
#[ts(export)]
pub struct AdvertiserForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(max = 255))]
    pub contact: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(custom(function = "optional_email"))]
    pub email: String,
    pub report: bool,
    #[validate(range(min = 1, max = 365))]
    pub report_interval: i32,
    pub report_status_changes: bool,
    pub one_campaign_per_page: bool,
    #[validate(length(max = 10000))]
    pub comments: String,
}

impl AdvertiserForm {
    /// Reports need somebody who gets them.
    fn check(&self) -> Result<(), Error> {
        let mut errors = problems_of(self);
        if self.email.is_empty() && (self.report || self.report_status_changes) {
            errors.add("email", problem("Required"));
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
    }
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AdvertiserItem {
    pub id: i64,
    pub name: String,
    pub campaigns: i64,
    pub running_campaigns: i64,
    pub updated_at: DateTime<Utc>,
}

async fn advertisers(
    State(app): State<Arc<App>>,
    actor: Actor,
) -> Result<Json<Vec<AdvertiserItem>>, Error> {
    use reoxide_entity::enums::CampaignStatus;
    let manager_id = actor.manager()?;
    let rows = advertiser::Entity::find()
        .filter(advertiser::Column::ManagerId.eq(manager_id))
        .order_by_asc(advertiser::Column::Name)
        .all(&app.db)
        .await?;
    let campaigns: Vec<(i64, CampaignStatus, i64)> = campaign::Entity::find()
        .select_only()
        .column(campaign::Column::AdvertiserId)
        .column(campaign::Column::Status)
        .expr_as(campaign::Column::Id.count(), "count")
        .inner_join(advertiser::Entity)
        .filter(advertiser::Column::ManagerId.eq(manager_id))
        .group_by(campaign::Column::AdvertiserId)
        .group_by(campaign::Column::Status)
        .into_tuple()
        .all(&app.db)
        .await?;
    let count = |id: i64, only_running: bool| {
        campaigns
            .iter()
            .filter(|row| row.0 == id && (!only_running || row.1 == CampaignStatus::Running))
            .map(|row| row.2)
            .sum()
    };
    let item = |row: advertiser::Model| AdvertiserItem {
        campaigns: count(row.id, false),
        running_campaigns: count(row.id, true),
        id: row.id,
        name: row.name,
        updated_at: row.updated_at,
    };
    Ok(Json(rows.into_iter().map(item).collect()))
}

async fn advertiser(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<AdvertiserView>, Error> {
    actor.manager()?;
    Ok(Json(actor.advertiser(&app.db, id).await?.row.into()))
}

fn subject(context: &'static str, id: i64, owner: Owner) -> Subject {
    Subject { context, id, parent_id: Some(owner.manager_id), owner }
}

async fn create_advertiser(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(form): Json<AdvertiserForm>,
) -> Result<Json<Created>, Error> {
    let manager_id = actor.manager()?;
    form.check()?;
    let db = app.db.begin().await?;
    let account_id = create_account(&db, AccountKind::Advertiser, &form.name).await?;
    let mut row = form.into_active_model();
    row.manager_id = Set(manager_id);
    row.account_id = Set(account_id);
    let row = row.insert(&db).await?;
    let owner = actor.advertiser(&db, row.id).await?.owner;
    audit::record(&db, &actor, subject("advertiser", row.id, owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

async fn update_advertiser(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(form): Json<AdvertiserForm>,
) -> Result<Json<AdvertiserView>, Error> {
    actor.manager()?;
    form.check()?;
    let before = actor.advertiser(&app.db, id).await?;
    let db = app.db.begin().await?;
    let mut row = form.into_active_model();
    row.id = Unchanged(id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    rename_account(&db, row.account_id, &row.name).await?;
    let subject = subject("advertiser", id, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(row.into()))
}

async fn delete_advertiser(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    actor.manager_who_deletes()?;
    let before = actor.advertiser(&app.db, id).await?;
    // What its banners were shown until now is stored while it is known whose they are.
    app.store_counts().await?;
    let db = app.db.begin().await?;
    let subject = subject("advertiser", id, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), None).await?;
    delete_account(&db, before.row.account_id).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

// Websites

view!(WebsiteView of website::Model {
    id: i64,
    account_id: i64,
    name: String,
    url: String,
    contact: String,
    email: String,
    comments: String,
});

#[derive(Debug, Clone, Deserialize, Validate, DeriveIntoActiveModel, TS)]
#[sea_orm(active_model = "website::ActiveModel")]
#[ts(export)]
pub struct WebsiteForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255), custom(function = "optional_url"))]
    pub url: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(max = 255))]
    pub contact: String,
    #[serde(deserialize_with = "trimmed")]
    #[validate(custom(function = "optional_email"))]
    pub email: String,
    #[validate(length(max = 10000))]
    pub comments: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct WebsiteItem {
    pub id: i64,
    pub name: String,
    pub url: String,
    pub zones: i64,
    pub updated_at: DateTime<Utc>,
}

async fn websites(
    State(app): State<Arc<App>>,
    actor: Actor,
) -> Result<Json<Vec<WebsiteItem>>, Error> {
    let manager_id = actor.manager()?;
    let rows = website::Entity::find()
        .filter(website::Column::ManagerId.eq(manager_id))
        .order_by_asc(website::Column::Name)
        .all(&app.db)
        .await?;
    let zones: Vec<(i64, i64)> = zone::Entity::find()
        .select_only()
        .column(zone::Column::WebsiteId)
        .expr_as(zone::Column::Id.count(), "count")
        .inner_join(website::Entity)
        .filter(website::Column::ManagerId.eq(manager_id))
        .group_by(zone::Column::WebsiteId)
        .into_tuple()
        .all(&app.db)
        .await?;
    let item = |row: website::Model| WebsiteItem {
        zones: zones.iter().find(|zones| zones.0 == row.id).map_or(0, |zones| zones.1),
        id: row.id,
        name: row.name,
        url: row.url,
        updated_at: row.updated_at,
    };
    Ok(Json(rows.into_iter().map(item).collect()))
}

async fn website(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<WebsiteView>, Error> {
    actor.manager()?;
    Ok(Json(actor.website(&app.db, id).await?.row.into()))
}

async fn insert_website(
    db: &impl ConnectionTrait,
    actor: &Actor,
    mut row: website::ActiveModel,
    name: &str,
) -> Result<i64, Error> {
    row.manager_id = Set(actor.manager()?);
    row.account_id = Set(create_account(db, AccountKind::Website, name).await?);
    let row = row.insert(db).await?;
    let owner = actor.website(db, row.id).await?.owner;
    audit::record(db, actor, subject("website", row.id, owner), None, Some(&row)).await?;
    Ok(row.id)
}

async fn create_website(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(form): Valid<WebsiteForm>,
) -> Result<Json<Created>, Error> {
    let db = app.db.begin().await?;
    let name = form.name.clone();
    let id = insert_website(&db, &actor, form.into_active_model(), &name).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id }))
}

async fn update_website(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<WebsiteForm>,
) -> Result<Json<WebsiteView>, Error> {
    actor.manager()?;
    let before = actor.website(&app.db, id).await?;
    let db = app.db.begin().await?;
    let mut row = form.into_active_model();
    row.id = Unchanged(id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    rename_account(&db, row.account_id, &row.name).await?;
    let subject = subject("website", id, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(row.into()))
}

async fn delete_website(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    actor.manager_who_deletes()?;
    let before = actor.website(&app.db, id).await?;
    let db = app.db.begin().await?;
    super::rule_sets::forget_sets_of_website(&db, &actor, &before.row).await?;
    let subject = subject("website", id, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), None).await?;
    delete_account(&db, before.row.account_id).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Copies a website with its zones, but not what is linked to them.
async fn copy_website(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    let original = actor.website(&app.db, id).await?.row;
    let db = app.db.begin().await?;
    let zones = zone::Entity::find()
        .filter(zone::Column::WebsiteId.eq(id))
        .order_by_asc(zone::Column::Id)
        .all(&db)
        .await?;
    let name = format!("Copy of {}", original.name);
    let row = website::ActiveModel {
        name: Set(name.clone()),
        url: Set(original.url),
        contact: Set(original.contact),
        email: Set(original.email),
        comments: Set(original.comments),
        ..Default::default()
    };
    let copy_id = insert_website(&db, &actor, row, &name).await?;
    for zone in zones {
        let mut row = zone.into_active_model().reset_all();
        row.id = sea_orm::NotSet;
        row.website_id = Set(copy_id);
        row.updated_at = Set(Utc::now());
        row.insert(&db).await?;
    }
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: copy_id }))
}

// Users

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AccountUsers {
    pub account: String,
    pub kind: AccountKind,
    pub users: Vec<AccountUser>,
    /// Permissions the current user can give to others.
    pub grantable: Vec<Permission>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AccountUser {
    pub id: i64,
    pub username: String,
    pub name: String,
    pub email: String,
    pub has_password: bool,
    pub has_second_factor: bool,
    pub permissions: Vec<Permission>,
    pub linked_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

/// The account, if the actor may manage its users. That takes an account above it, or the
/// permission for the own one.
async fn managed_account(
    app: &App,
    actor: &Actor,
    id: i64,
) -> Result<(account::Model, Owner), Error> {
    let account = account::Entity::find_by_id(id).one(&app.db).await?.ok_or(Error::NotFound)?;
    if account.id == actor.account.id {
        actor.require(Permission::SuperAccount)?;
    }
    let owner = match Scope::of(&app.db, &account).await? {
        Scope::Admin => {
            actor.admin()?;
            Owner {
                manager_id: 0,
                manager_account: id,
                advertiser_account: None,
                website_account: None,
            }
        }
        Scope::Manager { id: manager_id } => {
            if actor.scope != Scope::Admin && actor.account.id != id {
                return Err(Error::NotFound);
            }
            Owner {
                manager_id,
                manager_account: id,
                advertiser_account: None,
                website_account: None,
            }
        }
        Scope::Advertiser { id, .. } => actor.advertiser(&app.db, id).await?.owner,
        Scope::Website { id, .. } => actor.website(&app.db, id).await?.owner,
    };
    Ok((account, owner))
}

/// Nobody can give away more than they have.
fn can_grant(actor: &Actor, account: &account::Model) -> Vec<Permission> {
    let mut permissions = grantable(account.kind);
    if actor.account.id == account.id {
        permissions.retain(|permission| actor.can(*permission));
    }
    permissions
}

async fn users(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<AccountUsers>, Error> {
    let (account, _) = managed_account(&app, &actor, id).await?;
    let users = account_user::Entity::find()
        .filter(account_user::Column::AccountId.eq(id))
        .find_also_related(user::Entity)
        .order_by_asc(user::Column::Username)
        .all(&app.db)
        .await?;
    let ids: Vec<i64> = users.iter().map(|(link, _)| link.user_id).collect();
    let with_factor = factors::users_with_one(&app.db, &ids).await?;
    let users = users.into_iter().filter_map(|(link, user)| {
        let user = user?;
        Some(AccountUser {
            has_second_factor: with_factor.contains(&user.id),
            id: user.id,
            username: user.username,
            name: user.name,
            email: user.email,
            has_password: user.password_hash.is_some(),
            permissions: link.permissions.0,
            linked_at: link.linked_at,
            last_login_at: user.last_login_at,
        })
    });
    Ok(Json(AccountUsers {
        users: users.collect(),
        grantable: can_grant(&actor, &account),
        account: account.name,
        kind: account.kind,
    }))
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct NewUser {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 64))]
    pub username: String,
    /// Only for users that do not exist yet.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub permissions: Vec<Permission>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AddedUser {
    pub id: i64,
    pub is_new: bool,
    /// Where the user can set a password, if no email could be sent.
    pub password_link: Option<String>,
}

const USERNAME_RULE: &str = "Only letters, digits, dots and dashes";

fn is_username(name: &str) -> bool {
    let is_edge = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    name.len() >= 2
        && name.len() <= 64
        && is_edge(name.chars().next())
        && is_edge(name.chars().last())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

pub fn username(name: &str) -> Result<(), validator::ValidationError> {
    if is_username(name) { Ok(()) } else { Err(problem(USERNAME_RULE)) }
}

/// Whether the actor may add users who only belong to other accounts, and search for them.
fn can_link_others(app: &App, actor: &Actor) -> bool {
    let is_allowed = app.snapshot.load().settings.security.link_existing_users;
    actor.is_admin || (is_allowed && matches!(actor.scope, Scope::Manager { .. }))
}

async fn add_user(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(account_id): Path<i64>,
    Valid(form): Valid<NewUser>,
) -> Result<Json<AddedUser>, Error> {
    let (account, owner) = managed_account(&app, &actor, account_id).await?;
    let existing = user::Entity::find()
        .filter(super::equals_ignoring_case(user::Column::Username, &form.username))
        .one(&app.db)
        .await?;
    let db = app.db.begin().await?;
    let is_new = existing.is_none();
    let user = match existing {
        Some(user) => {
            if !can_link_others(&app, &actor) {
                return Err(Error::field("username", "This username is taken"));
            }
            user
        }
        None => {
            if !is_username(&form.username) {
                return Err(Error::field("username", USERNAME_RULE));
            }
            #[derive(Validate)]
            struct Details<'a> {
                #[validate(length(min = 1, max = 255))]
                name: &'a str,
                #[validate(email, length(max = 254))]
                email: &'a str,
            }
            let details = Details { name: form.name.trim(), email: form.email.trim() };
            details.validate()?;
            let row = user::ActiveModel {
                username: Set(form.username.clone()),
                name: Set(details.name.to_owned()),
                email: Set(details.email.to_owned()),
                default_account_id: Set(Some(account_id)),
                ..Default::default()
            };
            row.insert(&db).await?
        }
    };
    let allowed = can_grant(&actor, &account);
    let permissions = form.permissions.into_iter().filter(|p| allowed.contains(p)).collect();
    let link = account_user::ActiveModel {
        account_id: Set(account_id),
        user_id: Set(user.id),
        permissions: Set(Permissions(permissions)),
        linked_at: Set(Utc::now()),
    };
    let link = link.insert(&db).await.map_err(|error| match Error::from(error) {
        Error::Refused(_) => Error::field("username", "This user already has access"),
        other => other,
    })?;
    let subject = Subject { context: "user", id: user.id, parent_id: Some(account_id), owner };
    audit::record(&db, &actor, subject, None, Some(&Access::new(&user, &link))).await?;
    db.commit().await?;
    let password_link =
        if is_new { passwords::send_link(&app, &user, Reason::Welcome).await? } else { None };
    Ok(Json(AddedUser { id: user.id, is_new, password_link }))
}

/// What the audit log says about the access of a user.
#[derive(Serialize)]
struct Access {
    name: String,
    permissions: Vec<Permission>,
}

impl Access {
    fn new(user: &user::Model, link: &account_user::Model) -> Self {
        Self { name: user.username.clone(), permissions: link.permissions.0.clone() }
    }
}

async fn linked_user(
    app: &App,
    account_id: i64,
    user_id: i64,
) -> Result<(account_user::Model, user::Model), Error> {
    let found = account_user::Entity::find_by_id((account_id, user_id))
        .find_also_related(user::Entity)
        .one(&app.db)
        .await?;
    match found {
        Some((link, Some(user))) => Ok((link, user)),
        _ => Err(Error::NotFound),
    }
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct UserPermissions {
    pub permissions: Vec<Permission>,
}

async fn change_user(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((account_id, user_id)): Path<(i64, i64)>,
    Json(form): Json<UserPermissions>,
) -> Result<StatusCode, Error> {
    let (account, owner) = managed_account(&app, &actor, account_id).await?;
    let (link, user) = linked_user(&app, account_id, user_id).await?;
    let before = Access::new(&user, &link);
    let allowed = can_grant(&actor, &account);
    // What the actor cannot grant stays as it is.
    let kept = link.permissions.0.iter().copied().filter(|p| !allowed.contains(p));
    let mut permissions: Vec<_> =
        form.permissions.into_iter().filter(|p| allowed.contains(p)).chain(kept).collect();
    permissions.sort_unstable();
    permissions.dedup();
    let db = app.db.begin().await?;
    let mut row = link.into_active_model();
    row.permissions = Set(Permissions(permissions));
    let link = row.update(&db).await?;
    let subject = Subject { context: "user", id: user_id, parent_id: Some(account_id), owner };
    let after = Access::new(&user, &link);
    audit::record(&db, &actor, subject, Some(&before), Some(&after)).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_user(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((account_id, user_id)): Path<(i64, i64)>,
) -> Result<StatusCode, Error> {
    let (account, owner) = managed_account(&app, &actor, account_id).await?;
    let (link, user) = linked_user(&app, account_id, user_id).await?;
    let db = app.db.begin().await?;
    if account.kind == AccountKind::Admin {
        // Locks the links, so that two administrators cannot remove each other.
        let links = account_user::Entity::find()
            .filter(account_user::Column::AccountId.eq(account_id))
            .lock_exclusive()
            .all(&db)
            .await?;
        if links.len() < 2 {
            return Err(Error::refused("The last administrator cannot be removed"));
        }
    }
    let subject = Subject { context: "user", id: user_id, parent_id: Some(account_id), owner };
    audit::record(&db, &actor, subject, Some(&Access::new(&user, &link)), None).await?;
    account_user::Entity::delete_by_id((account_id, user_id)).exec(&db).await?;
    delete_user_without_account(&db, user_id).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct SentPasswordLink {
    pub password_link: Option<String>,
}

async fn send_password_link(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((account_id, user_id)): Path<(i64, i64)>,
) -> Result<Json<SentPasswordLink>, Error> {
    managed_account(&app, &actor, account_id).await?;
    let (_, user) = linked_user(&app, account_id, user_id).await?;
    let reason = if user.password_hash.is_none() { Reason::Welcome } else { Reason::Forgotten };
    let link = passwords::send_link(&app, &user, reason).await?;
    match link {
        None => Ok(Json(SentPasswordLink { password_link: None })),
        // The user may belong to other accounts, which the actor must not get into this way.
        Some(_) if !actor.is_admin => Err(Error::refused("The email could not be sent")),
        link => Ok(Json(SentPasswordLink { password_link: link })),
    }
}

/// For somebody who has lost their phone and the recovery codes. They set up a new second factor the
/// next time they log in.
async fn reset_second_factor(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path((account_id, user_id)): Path<(i64, i64)>,
) -> Result<StatusCode, Error> {
    if !actor.is_admin {
        return Err(Error::Forbidden);
    }
    let (_, owner) = managed_account(&app, &actor, account_id).await?;
    let (_, user) = linked_user(&app, account_id, user_id).await?;
    // The preferences ask for the password, and this must not be a way around it.
    if user.id == actor.user.id {
        return Err(Error::refused("Your own second factor is in your preferences"));
    }
    #[derive(Serialize)]
    struct SecondFactor<'a> {
        name: &'a str,
        second_factor: bool,
    }
    let state = |second_factor| SecondFactor { name: &user.username, second_factor };
    let db = app.db.begin().await?;
    factors::reset(&db, user.id).await?;
    let subject = Subject { context: "user", id: user_id, parent_id: Some(account_id), owner };
    audit::record(&db, &actor, subject, Some(&state(true)), Some(&state(false))).await?;
    db.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct UserSearch {
    query: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct FoundUser {
    pub id: i64,
    pub username: String,
    pub name: String,
}

/// Suggestions while typing the name of a user to add.
async fn find_users(
    State(app): State<Arc<App>>,
    actor: Actor,
    axum::extract::Query(search): axum::extract::Query<UserSearch>,
) -> Result<Json<Vec<FoundUser>>, Error> {
    if !can_link_others(&app, &actor) || search.query.trim().is_empty() {
        return Ok(Json(Vec::new()));
    }
    actor.require(Permission::SuperAccount)?;
    let users = user::Entity::find()
        .filter(
            sea_orm::Condition::any()
                .add(super::contains(user::Column::Username, search.query.trim()))
                .add(super::contains(user::Column::Name, search.query.trim())),
        )
        .order_by_asc(user::Column::Username)
        .limit(20)
        .all(&app.db)
        .await?;
    let found = |row: user::Model| FoundUser { id: row.id, username: row.username, name: row.name };
    Ok(Json(users.into_iter().map(found).collect()))
}

/// One at a time, so that only one can be the first.
pub async fn lock_administrators(db: &impl ConnectionTrait) -> Result<(), DbErr> {
    const ADMINISTRATORS: i64 = 0x7261_6461;
    // There may be no row to lock yet. It ends with the transaction.
    let lock = Func::cust("pg_advisory_xact_lock").arg(ADMINISTRATORS);
    db.query_one(Query::select().expr(lock)).await?;
    Ok(())
}

pub async fn has_administrator(db: &impl ConnectionTrait) -> Result<bool, DbErr> {
    let links = account_user::Entity::find()
        .inner_join(account::Entity)
        .filter(account::Column::Kind.eq(AccountKind::Admin));
    Ok(links.count(db).await? > 0)
}

async fn link(db: &impl ConnectionTrait, account_id: i64, user_id: i64) -> Result<(), DbErr> {
    let link = account_user::ActiveModel {
        account_id: Set(account_id),
        user_id: Set(user_id),
        permissions: Set(Permissions::default()),
        linked_at: Set(Utc::now()),
    };
    link.insert(db).await?;
    Ok(())
}

pub struct Administrator<'a> {
    pub username: &'a str,
    pub email: &'a str,
    pub password_hash: String,
}

pub async fn first_manager(db: &impl ConnectionTrait) -> Result<Option<manager::Model>, DbErr> {
    manager::Entity::find().order_by_asc(manager::Column::Id).one(db).await
}

pub async fn add_default_manager(
    db: &impl ConnectionTrait,
    email: &str,
) -> Result<manager::Model, DbErr> {
    let name = "Default manager";
    let row = manager::ActiveModel {
        account_id: Set(create_account(db, AccountKind::Manager, name).await?),
        name: Set(name.to_owned()),
        status: Set(ManagerStatus::Active),
        email: Set(email.to_owned()),
        ..Default::default()
    };
    row.insert(db).await
}

/// Creates an administrator, with the administrator account if needed. Like Revive's
/// `OA_Upgrade::putAdmin`, the first one also gets a manager and starts there, as that is where
/// advertisers and websites are added. There may be one already, with the sample. Returns the id of
/// the administrator account too.
pub async fn add_administrator(
    db: &impl ConnectionTrait,
    new: Administrator<'_>,
) -> Result<(user::Model, i64), DbErr> {
    let is_first = !has_administrator(db).await?;
    let admin = account::Entity::find()
        .filter(account::Column::Kind.eq(AccountKind::Admin))
        .one(db)
        .await?;
    let admin = match admin {
        Some(account) => account.id,
        None => create_account(db, AccountKind::Admin, "Administrator account").await?,
    };
    let manager = match first_manager(db).await? {
        None => Some(add_default_manager(db, new.email).await?.account_id),
        Some(_) if !is_first => None,
        Some(manager) => {
            let account_id = manager.account_id;
            if manager.email.is_empty() {
                let mut row = manager.into_active_model();
                row.email = Set(new.email.to_owned());
                row.update(db).await?;
            }
            Some(account_id)
        }
    };
    let row = user::ActiveModel {
        username: Set(new.username.to_owned()),
        name: Set(new.username.to_owned()),
        email: Set(new.email.to_owned()),
        password_hash: Set(Some(new.password_hash)),
        default_account_id: Set(Some(manager.unwrap_or(admin))),
        ..Default::default()
    };
    let user = row.insert(db).await?;
    for account_id in [Some(admin), manager].into_iter().flatten() {
        link(db, account_id, user.id).await?;
    }
    Ok((user, admin))
}

/// The same from the command line, also for further administrators.
pub async fn create_admin(
    db: &impl ConnectionTrait,
    username: &str,
    email: &str,
    password: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(is_username(username), "not a valid username");
    let password_hash = passwords::hash(password).await?;
    lock_administrators(db).await?;
    add_administrator(db, Administrator { username, email, password_hash }).await?;
    Ok(())
}

/// For administrators who have locked themselves out.
pub async fn reset_second_factor_of(db: &DatabaseConnection, username: &str) -> anyhow::Result<()> {
    let user = user::Entity::find()
        .filter(super::equals_ignoring_case(user::Column::Username, username))
        .one(db)
        .await?;
    let user = user.ok_or_else(|| anyhow::anyhow!("there is no user {username}"))?;
    let transaction = db.begin().await?;
    factors::reset(&transaction, user.id).await?;
    Ok(transaction.commit().await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames_are_short_and_begin_and_end_with_a_letter_or_digit() {
        assert!(is_username("anna.b-c_d"));
        assert!(is_username(&"a".repeat(64)));
        assert!(!is_username(&"a".repeat(65)));
        assert!(!is_username(".anna"));
        assert!(!is_username("anna-"));
        assert!(!is_username("a"));
        assert!(!is_username("an na"));
    }

    #[test]
    fn email_addresses_fit_into_a_mail_header() {
        assert!(optional_email("").is_ok());
        assert!(optional_email("anna@example.com").is_ok());
        let long = format!("{}@example.com", "a".repeat(250));
        assert!(optional_email(&long).is_err());
        assert!(optional_email("anna").is_err());
    }
}
