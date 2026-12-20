//! Trackers, their variables and codes, and the campaigns they count conversions for.
//!
//! Rules from Revive's `tracker-*.php` and `campaign-trackers.php`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use reoxide_entity::enums::{
    ConversionStatus, TrackerKind, VariableMethod, VariablePurpose, VariableType,
};
use reoxide_entity::{
    campaign, campaign_tracker, tracker, tracker_append_code, tracker_variable, variable_website,
    website,
};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ActiveValue::Unchanged, ColumnTrait, ConnectionTrait,
    DeriveIntoActiveModel, EntityTrait, IntoActiveModel, NotSet, QueryFilter, QueryOrder,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

use super::access::{Actor, Owner};
use super::audit::{self, Subject};
use super::error::{Error, Valid, problem};
use super::{Created, trimmed, view};
use crate::app::App;

pub fn router() -> Router<Arc<App>> {
    Router::new()
        .route("/trackers", get(list).post(create))
        .route("/trackers/{id}", get(show).put(update).delete(delete))
        .route("/trackers/{id}/copies", post(copy))
        .route("/trackers/{id}/advertiser", put(change_advertiser))
        .route("/trackers/{id}/campaigns", get(tracker_campaigns).put(link_tracker_campaigns))
        .route("/trackers/{id}/variables", get(variables).put(update_variables))
        .route("/trackers/{id}/codes", get(codes).put(update_codes))
        .route("/campaigns/{id}/trackers", get(campaign_trackers).put(link_campaign_trackers))
}

view!(TrackerView of tracker::Model {
    id: i64,
    advertiser_id: i64,
    name: String,
    description: String,
    status: ConversionStatus,
    kind: TrackerKind,
    view_window: i32,
    click_window: i32,
    link_campaigns: bool,
    variable_method: VariableMethod,
});

pub const YEAR: i32 = 365 * 24 * 3600;

#[derive(Debug, Clone, Deserialize, Validate, DeriveIntoActiveModel, TS)]
#[sea_orm(active_model = "tracker::ActiveModel")]
#[ts(export)]
pub struct TrackerForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    #[validate(length(max = 10000))]
    pub description: String,
    /// Status of new conversions.
    #[validate(custom(function = "offered_status"))]
    pub status: ConversionStatus,
    pub kind: TrackerKind,
    /// Seconds after a view or click in which a conversion counts for it.
    #[validate(range(min = 0, max = YEAR))]
    pub view_window: i32,
    #[validate(range(min = 0, max = YEAR))]
    pub click_window: i32,
    pub link_campaigns: bool,
}

/// The other statuses are decided for each conversion.
fn offered_status(status: &ConversionStatus) -> Result<(), validator::ValidationError> {
    if is_offered(*status) { Ok(()) } else { Err(problem("This status cannot be a default")) }
}

pub fn is_offered(status: ConversionStatus) -> bool {
    use ConversionStatus::*;
    matches!(status, Ignored | Pending | Approved)
}

#[derive(Debug, Deserialize)]
pub struct Filter {
    advertiser_id: i64,
}

async fn list(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<TrackerView>>, Error> {
    actor.manager()?;
    actor.advertiser(&app.db, filter.advertiser_id).await?;
    let rows = tracker::Entity::find()
        .filter(tracker::Column::AdvertiserId.eq(filter.advertiser_id))
        .order_by_asc(tracker::Column::Name)
        .order_by_asc(tracker::Column::Id)
        .all(&app.db)
        .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<TrackerView>, Error> {
    actor.manager()?;
    Ok(Json(actor.tracker(&app.db, id).await?.row.into()))
}

fn subject(context: &'static str, row: &tracker::Model, owner: Owner) -> Subject {
    Subject { context, id: row.id, parent_id: Some(row.advertiser_id), owner }
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct NewTracker {
    pub advertiser_id: i64,
    #[serde(flatten)]
    #[validate(nested)]
    pub form: TrackerForm,
}

async fn create(
    State(app): State<Arc<App>>,
    actor: Actor,
    Valid(new): Valid<NewTracker>,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    let owner = actor.advertiser(&app.db, new.advertiser_id).await?.owner;
    let db = app.db.begin().await?;
    let mut row = new.form.into_active_model();
    row.advertiser_id = Set(new.advertiser_id);
    row.variable_method = Set(VariableMethod::Default);
    let row = row.insert(&db).await?;
    audit::record(&db, &actor, subject("tracker", &row, owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<TrackerForm>,
) -> Result<Json<TrackerView>, Error> {
    actor.manager()?;
    let before = actor.tracker(&app.db, id).await?;
    let db = app.db.begin().await?;
    let mut row = form.into_active_model();
    row.id = Unchanged(id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    let subject = subject("tracker", &row, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(row.into()))
}

async fn delete(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    actor.manager_who_deletes()?;
    let before = actor.tracker(&app.db, id).await?;
    let db = app.db.begin().await?;
    let subject = subject("tracker", &before, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), None).await?;
    tracker::Entity::delete_by_id(id).exec(&db).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MoveTracker {
    pub advertiser_id: i64,
}

/// Campaigns belong to an advertiser, so the tracker loses its links to them. Conversions it has
/// counted stay with their campaigns.
async fn change_advertiser(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(target): Json<MoveTracker>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let before = actor.tracker(&app.db, id).await?;
    actor.advertiser(&app.db, target.advertiser_id).await?;
    if before.advertiser_id == target.advertiser_id {
        return Ok(StatusCode::NO_CONTENT);
    }
    let db = app.db.begin().await?;
    campaign_tracker::Entity::delete_many()
        .filter(campaign_tracker::Column::TrackerId.eq(id))
        .exec(&db)
        .await?;
    let mut row = before.row.clone().into_active_model();
    row.advertiser_id = Set(target.advertiser_id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    let subject = subject("tracker", &row, before.owner);
    audit::record(&db, &actor, subject, Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}

/// Copies a tracker with its variables, codes and campaigns.
async fn copy(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    let original = actor.tracker(&app.db, id).await?;
    let db = app.db.begin().await?;
    let mut row = original.row.clone().into_active_model().reset_all();
    row.id = NotSet;
    row.name = Set(format!("Copy of {}", original.name));
    row.updated_at = Set(Utc::now());
    let row = row.insert(&db).await?;
    let links = campaign_tracker::Entity::find()
        .filter(campaign_tracker::Column::TrackerId.eq(id))
        .all(&db)
        .await?;
    for link in links {
        let mut link = link.into_active_model().reset_all();
        link.tracker_id = Set(row.id);
        link.insert(&db).await?;
    }
    for code in load_codes(&db, id).await? {
        let mut code = code.into_active_model().reset_all();
        code.id = NotSet;
        code.tracker_id = Set(row.id);
        code.insert(&db).await?;
    }
    for (variable, websites) in load_variables(&db, id).await? {
        let mut copy = variable.into_active_model().reset_all();
        copy.id = NotSet;
        copy.tracker_id = Set(row.id);
        let copy = copy.insert(&db).await?;
        for exception in websites {
            let mut exception = exception.into_active_model().reset_all();
            exception.variable_id = Set(copy.id);
            exception.insert(&db).await?;
        }
    }
    let subject = subject("tracker", &row, original.owner);
    audit::record(&db, &actor, subject, None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(Created { id: row.id }))
}

// Links to campaigns

/// A campaign of a tracker, or a tracker of a campaign.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct TrackerLink {
    pub id: i64,
    pub name: String,
    pub linked: bool,
    /// Status of new conversions.
    pub status: ConversionStatus,
}

#[derive(Debug, Clone, Deserialize, Validate, TS)]
#[ts(export)]
pub struct LinkedTracker {
    pub id: i64,
    #[validate(custom(function = "offered_status"))]
    pub status: ConversionStatus,
}

/// All links. Those that are missing are removed.
#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct TrackerLinks {
    #[validate(nested)]
    pub links: Vec<LinkedTracker>,
}

async fn tracker_campaigns(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Vec<TrackerLink>>, Error> {
    actor.manager()?;
    let tracker = actor.tracker(&app.db, id).await?.row;
    let links = campaign_tracker::Entity::find()
        .filter(campaign_tracker::Column::TrackerId.eq(id))
        .all(&app.db)
        .await?;
    let links: HashMap<i64, ConversionStatus> =
        links.into_iter().map(|link| (link.campaign_id, link.status)).collect();
    let campaigns = campaign::Entity::find()
        .filter(campaign::Column::AdvertiserId.eq(tracker.advertiser_id))
        .order_by_asc(campaign::Column::Name)
        .all(&app.db)
        .await?;
    let link = |campaign: campaign::Model| TrackerLink {
        linked: links.contains_key(&campaign.id),
        status: links.get(&campaign.id).copied().unwrap_or(tracker.status),
        id: campaign.id,
        name: campaign.name,
    };
    Ok(Json(campaigns.into_iter().map(link).collect()))
}

#[derive(Serialize)]
struct Links {
    name: String,
    links: Vec<(i64, ConversionStatus)>,
}

async fn link_tracker_campaigns(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<TrackerLinks>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let tracker = actor.tracker(&app.db, id).await?;
    let db = app.db.begin().await?;
    let before = campaign_tracker::Entity::find()
        .filter(campaign_tracker::Column::TrackerId.eq(id))
        .order_by_asc(campaign_tracker::Column::CampaignId)
        .all(&db)
        .await?;
    campaign_tracker::Entity::delete_many()
        .filter(campaign_tracker::Column::TrackerId.eq(id))
        .exec(&db)
        .await?;
    let mut after = Vec::new();
    for link in form.links {
        let campaign = actor.campaign(&db, link.id).await?;
        if campaign.advertiser_id != tracker.advertiser_id {
            return Err(Error::NotFound);
        }
        let row = campaign_tracker::ActiveModel {
            campaign_id: Set(link.id),
            tracker_id: Set(id),
            status: Set(link.status),
        };
        row.insert(&db).await?;
        after.push((link.id, link.status));
    }
    after.sort_by_key(|link| link.0);
    let before = before.iter().map(|link| (link.campaign_id, link.status)).collect();
    let links = |links| Links { name: tracker.name.clone(), links };
    let subject = subject("tracker_campaigns", &tracker, tracker.owner);
    audit::record(&db, &actor, subject, Some(&links(before)), Some(&links(after))).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CampaignTrackers {
    pub view_window: i32,
    pub click_window: i32,
    pub trackers: Vec<TrackerLink>,
}

async fn campaign_trackers(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<CampaignTrackers>, Error> {
    actor.manager()?;
    let campaign = actor.campaign(&app.db, id).await?.row;
    let links = campaign_tracker::Entity::find()
        .filter(campaign_tracker::Column::CampaignId.eq(id))
        .all(&app.db)
        .await?;
    let links: HashMap<i64, ConversionStatus> =
        links.into_iter().map(|link| (link.tracker_id, link.status)).collect();
    let trackers = tracker::Entity::find()
        .filter(tracker::Column::AdvertiserId.eq(campaign.advertiser_id))
        .order_by_asc(tracker::Column::Name)
        .all(&app.db)
        .await?;
    let link = |tracker: tracker::Model| TrackerLink {
        linked: links.contains_key(&tracker.id),
        status: links.get(&tracker.id).copied().unwrap_or(tracker.status),
        id: tracker.id,
        name: tracker.name,
    };
    Ok(Json(CampaignTrackers {
        view_window: campaign.view_window,
        click_window: campaign.click_window,
        trackers: trackers.into_iter().map(link).collect(),
    }))
}

#[derive(Debug, Deserialize, Validate, TS)]
#[ts(export)]
pub struct CampaignTrackersForm {
    #[validate(range(min = 0, max = YEAR))]
    pub view_window: i32,
    #[validate(range(min = 0, max = YEAR))]
    pub click_window: i32,
    #[validate(nested)]
    pub links: Vec<LinkedTracker>,
}

async fn link_campaign_trackers(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<CampaignTrackersForm>,
) -> Result<StatusCode, Error> {
    #[derive(Serialize)]
    struct Tracking {
        name: String,
        view_window: i32,
        click_window: i32,
        links: Vec<(i64, ConversionStatus)>,
    }
    actor.manager()?;
    let campaign = actor.campaign(&app.db, id).await?;
    let db = app.db.begin().await?;
    let before = campaign_tracker::Entity::find()
        .filter(campaign_tracker::Column::CampaignId.eq(id))
        .order_by_asc(campaign_tracker::Column::TrackerId)
        .all(&db)
        .await?;
    campaign_tracker::Entity::delete_many()
        .filter(campaign_tracker::Column::CampaignId.eq(id))
        .exec(&db)
        .await?;
    let mut after = Vec::new();
    for link in form.links {
        let tracker = actor.tracker(&db, link.id).await?;
        if tracker.advertiser_id != campaign.advertiser_id {
            return Err(Error::NotFound);
        }
        let row = campaign_tracker::ActiveModel {
            campaign_id: Set(id),
            tracker_id: Set(link.id),
            status: Set(link.status),
        };
        row.insert(&db).await?;
        after.push((link.id, link.status));
    }
    after.sort_by_key(|link| link.0);
    let mut row = campaign.row.clone().into_active_model();
    row.view_window = Set(form.view_window);
    row.click_window = Set(form.click_window);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    let before = Tracking {
        name: row.name.clone(),
        view_window: campaign.view_window,
        click_window: campaign.click_window,
        links: before.iter().map(|link| (link.tracker_id, link.status)).collect(),
    };
    let after = Tracking {
        name: row.name.clone(),
        view_window: row.view_window,
        click_window: row.click_window,
        links: after,
    };
    let subject = Subject {
        context: "campaign_trackers",
        id,
        parent_id: Some(row.advertiser_id),
        owner: campaign.owner,
    };
    audit::record(&db, &actor, subject, Some(&before), Some(&after)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}

// Variables

#[derive(Debug, Clone, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct VariableForm {
    /// Empty for new variables.
    pub id: Option<i64>,
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(max = 255))]
    pub name: String,
    #[validate(length(max = 1000))]
    pub description: String,
    pub data_type: VariableType,
    pub purpose: Option<VariablePurpose>,
    pub reject_if_empty: bool,
    pub is_unique: bool,
    #[validate(range(min = 0, max = YEAR))]
    pub unique_window: i32,
    /// JavaScript that reads the value, if the tracker uses its own code.
    #[validate(length(max = 10000))]
    pub code: String,
    /// Whether websites see the values. `websites` are the exceptions.
    pub hidden: bool,
    pub websites: Vec<i64>,
}

#[derive(Debug, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct TrackerVariables {
    pub variable_method: VariableMethod,
    #[validate(nested)]
    pub variables: Vec<VariableForm>,
}

type VariableRows = Vec<(tracker_variable::Model, Vec<variable_website::Model>)>;

async fn load_variables(db: &impl ConnectionTrait, tracker_id: i64) -> Result<VariableRows, Error> {
    let rows = tracker_variable::Entity::find()
        .filter(tracker_variable::Column::TrackerId.eq(tracker_id))
        .order_by_asc(tracker_variable::Column::Id)
        .all(db)
        .await?;
    let ids = rows.iter().map(|row| row.id);
    let websites = variable_website::Entity::find()
        .filter(variable_website::Column::VariableId.is_in(ids))
        .order_by_asc(variable_website::Column::WebsiteId)
        .all(db)
        .await?;
    let of = |id: i64| websites.iter().filter(|row| row.variable_id == id).cloned().collect();
    Ok(rows.into_iter().map(|row| (of(row.id), row)).map(|(of, row)| (row, of)).collect())
}

fn variable_forms(rows: VariableRows) -> Vec<VariableForm> {
    let form = |(row, websites): (tracker_variable::Model, Vec<variable_website::Model>)| {
        // Entries that say the same as the default make no difference.
        let exceptions = websites.iter().filter(|website| website.visible == row.hidden);
        VariableForm {
            id: Some(row.id),
            websites: exceptions.map(|website| website.website_id).collect(),
            name: row.name,
            description: row.description,
            data_type: row.data_type,
            purpose: row.purpose,
            reject_if_empty: row.reject_if_empty,
            is_unique: row.is_unique,
            unique_window: row.unique_window,
            code: row.code,
            hidden: row.hidden,
        }
    };
    rows.into_iter().map(form).collect()
}

async fn variables(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<TrackerVariables>, Error> {
    actor.manager()?;
    let tracker = actor.tracker(&app.db, id).await?.row;
    Ok(Json(TrackerVariables {
        variable_method: tracker.variable_method,
        variables: variable_forms(load_variables(&app.db, id).await?),
    }))
}

impl TrackerVariables {
    fn check(&self) -> Result<(), Error> {
        /// Parameters of the tag itself.
        const RESERVED_NAMES: [&str; 4] = ["trackerid", "conversion", "append", "cb"];
        let mut errors = ValidationErrors::new();
        let mut names = HashSet::new();
        for (index, variable) in self.variables.iter().enumerate() {
            let name = &variable.name;
            let mut reject = |message: &'static str| {
                let field = format!("variables.{index}.name").into();
                let problems = ValidationErrorsKind::Field(vec![problem(message)]);
                errors.errors_mut().insert(field, problems);
            };
            let is_start = |c: char| c.is_ascii_alphabetic() || c == '_';
            let is_name = name.starts_with(is_start)
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if name.is_empty() {
                reject("Required");
            } else if !is_name {
                reject("Only letters, digits and underscores, and no digit at the start");
            } else if RESERVED_NAMES.contains(&name.as_str()) {
                reject("This name is reserved");
            } else if !names.insert(name) {
                reject("Another variable has this name");
            }
        }
        if self.variables.iter().filter(|variable| variable.is_unique).count() > 1 {
            errors.add("variables", problem("Only one variable can be unique"));
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.into()) }
    }
}

async fn update_variables(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<TrackerVariables>,
) -> Result<Json<TrackerVariables>, Error> {
    #[derive(Serialize)]
    struct Audited {
        name: String,
        variable_method: VariableMethod,
        variables: Vec<VariableForm>,
    }
    let manager_id = actor.manager()?;
    form.check()?;
    let tracker = actor.tracker(&app.db, id).await?;
    let db = app.db.begin().await?;
    let before = variable_forms(load_variables(&db, id).await?);
    let known: HashSet<i64> = before.iter().filter_map(|variable| variable.id).collect();
    let kept: HashSet<i64> = form.variables.iter().filter_map(|variable| variable.id).collect();
    if !kept.is_subset(&known) {
        return Err(Error::NotFound);
    }
    tracker_variable::Entity::delete_many()
        .filter(tracker_variable::Column::TrackerId.eq(id))
        .filter(tracker_variable::Column::Id.is_not_in(kept.iter().copied()))
        .exec(&db)
        .await?;
    let websites: HashSet<i64> =
        form.variables.iter().flat_map(|variable| variable.websites.iter().copied()).collect();
    let own = website::Entity::find()
        .filter(website::Column::ManagerId.eq(manager_id))
        .filter(website::Column::Id.is_in(websites.iter().copied()))
        .all(&db)
        .await?;
    if own.len() != websites.len() {
        return Err(Error::NotFound);
    }
    for variable in form.variables {
        let mut row = tracker_variable::ActiveModel {
            id: NotSet,
            tracker_id: Set(id),
            name: Set(variable.name),
            description: Set(variable.description),
            data_type: Set(variable.data_type),
            purpose: Set(variable.purpose),
            reject_if_empty: Set(variable.reject_if_empty),
            is_unique: Set(variable.is_unique),
            unique_window: Set(variable.unique_window),
            code: Set(variable.code),
            hidden: Set(variable.hidden),
        };
        let row = match variable.id {
            Some(id) => {
                row.id = Unchanged(id);
                variable_website::Entity::delete_many()
                    .filter(variable_website::Column::VariableId.eq(id))
                    .exec(&db)
                    .await?;
                row.update(&db).await?
            }
            None => row.insert(&db).await?,
        };
        for website_id in variable.websites {
            let exception = variable_website::ActiveModel {
                variable_id: Set(row.id),
                website_id: Set(website_id),
                visible: Set(row.hidden),
            };
            exception.insert(&db).await?;
        }
    }
    let mut row = tracker.row.clone().into_active_model();
    row.variable_method = Set(form.variable_method);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    let after = variable_forms(load_variables(&db, id).await?);
    let audited =
        |variable_method, variables| Audited { name: row.name.clone(), variable_method, variables };
    let subject = subject("tracker_variables", &row, tracker.owner);
    let (old, new) =
        (audited(tracker.variable_method, before), audited(row.variable_method, after.clone()));
    audit::record(&db, &actor, subject, Some(&old), Some(&new)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(Json(TrackerVariables { variable_method: row.variable_method, variables: after }))
}

// Codes added to the conversion page

#[derive(Debug, Clone, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct AppendCode {
    #[validate(length(max = 100_000))]
    pub code: String,
    pub paused: bool,
}

#[derive(Debug, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct AppendCodes {
    #[validate(nested, length(max = 100))]
    pub codes: Vec<AppendCode>,
}

async fn load_codes(
    db: &impl ConnectionTrait,
    tracker_id: i64,
) -> Result<Vec<tracker_append_code::Model>, Error> {
    let codes = tracker_append_code::Entity::find()
        .filter(tracker_append_code::Column::TrackerId.eq(tracker_id))
        .order_by_asc(tracker_append_code::Column::Position)
        .all(db)
        .await?;
    Ok(codes)
}

async fn codes(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<AppendCodes>, Error> {
    actor.manager()?;
    actor.tracker(&app.db, id).await?;
    let codes = load_codes(&app.db, id).await?;
    let code = |row: tracker_append_code::Model| AppendCode { code: row.code, paused: row.paused };
    Ok(Json(AppendCodes { codes: codes.into_iter().map(code).collect() }))
}

async fn update_codes(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<AppendCodes>,
) -> Result<StatusCode, Error> {
    #[derive(Serialize)]
    struct Audited {
        name: String,
        codes: Vec<AppendCode>,
    }
    actor.manager()?;
    let tracker = actor.tracker(&app.db, id).await?;
    let db = app.db.begin().await?;
    let before = load_codes(&db, id).await?;
    tracker_append_code::Entity::delete_many()
        .filter(tracker_append_code::Column::TrackerId.eq(id))
        .exec(&db)
        .await?;
    let codes: Vec<_> =
        form.codes.into_iter().filter(|code| !code.code.trim().is_empty()).collect();
    for (position, code) in (0..).zip(&codes) {
        let row = tracker_append_code::ActiveModel {
            tracker_id: Set(id),
            position: Set(position),
            code: Set(code.code.clone()),
            paused: Set(code.paused),
            ..Default::default()
        };
        row.insert(&db).await?;
    }
    let before = before.into_iter().map(|row| AppendCode { code: row.code, paused: row.paused });
    let audited = |codes| Audited { name: tracker.name.clone(), codes };
    let subject = subject("tracker_codes", &tracker, tracker.owner);
    let (before, after) = (audited(before.collect()), audited(codes));
    audit::record(&db, &actor, subject, Some(&before), Some(&after)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}
