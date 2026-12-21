//! Banners.
//!
//! Rules from Revive's `banner-edit.php` and its video banner plugins.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use reoxide_core::model::{Creative, ImageSource};
use reoxide_core::vast::{Overlay, Video, VideoSource};
use reoxide_entity::enums::{BannerKind, BannerStatus, Permission, Rules};
use reoxide_entity::{advertiser, banner, banner_zone, campaign};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DerivePartialModel,
    EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
    TransactionTrait,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use validator::{Validate, ValidationErrors, ValidationErrorsKind};

use super::access::{Actor, Owner, Scope};
use super::audit::{self, Subject};
use super::campaigns::{StatusChange, copy_banner, forget_companion, set_companion};
use super::error::{Error, Valid, problem, problems_of};
use super::linger::linger;
use super::uploads::{self, Permit, Received, Upload};
use super::{Created, links, trimmed};
use crate::app::App;
use crate::delivery::{serve::Addresses, tags};

pub fn router() -> Router<Arc<App>> {
    let uploads = Router::new()
        .route("/banners", get(list).post(create))
        .route("/banners/{id}", get(show).put(update).delete(delete))
        // A video with the image above it, and some room for the form around them.
        .layer(DefaultBodyLimit::max(uploads::MAX_VIDEO + uploads::MAX_IMAGE + 1024 * 1024))
        .layer(middleware::from_fn(linger));
    Router::new()
        .merge(uploads)
        .route("/banners/status", put(change_status))
        .route("/banners/{id}/advanced", put(update_advanced))
        .route("/banners/{id}/copies", post(copy))
        .route("/banners/{id}/campaign", put(change_campaign))
        .route("/banners/{id}/preview", get(preview))
}

type Check = fn(Vec<u8>) -> Result<Upload, String>;

#[derive(Debug, Clone, Serialize, Deserialize, Validate, TS)]
#[ts(export)]
pub struct BannerForm {
    #[serde(deserialize_with = "trimmed")]
    #[validate(length(min = 1, max = 255))]
    pub name: String,
    #[serde(default, deserialize_with = "trimmed")]
    #[validate(length(max = 8000), custom(function = "super::accounts::optional_destination"))]
    pub click_url: String,
    #[serde(default, deserialize_with = "trimmed")]
    #[validate(length(max = 64))]
    pub target: String,
    #[serde(default)]
    #[validate(length(max = 1000))]
    pub alt: String,
    /// The text of a text banner, or the text below an image.
    #[serde(default)]
    #[validate(length(max = 10000))]
    pub body: String,
    #[serde(default, deserialize_with = "trimmed")]
    #[validate(length(max = 8000), custom(function = "super::accounts::optional_url"))]
    pub image_url: String,
    #[serde(default)]
    #[validate(length(max = 1_000_000))]
    pub html: String,
    /// Ad server the HTML comes from. `none` leaves its links as they are.
    #[serde(default)]
    #[validate(length(max = 64))]
    pub ad_server: String,
    #[serde(default)]
    pub iframe_friendly: bool,
    /// 0 by 0 for HTML that adapts to any size, or to take the size of the uploaded file.
    #[serde(default)]
    #[validate(range(min = 0, max = 100_000))]
    pub width: i32,
    #[serde(default)]
    #[validate(range(min = 0, max = 100_000))]
    pub height: i32,
    #[serde(default)]
    pub video: Option<Video>,
    /// The rest is only for managers.
    #[validate(range(min = 1, max = 1_000_000))]
    pub weight: i32,
    #[serde(default)]
    #[validate(length(max = 1000))]
    pub keywords: String,
    #[serde(default)]
    #[validate(length(max = 10000))]
    pub comments: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BannerView {
    pub id: i64,
    pub campaign_id: i64,
    pub campaign: String,
    pub advertiser_id: i64,
    pub advertiser: String,
    pub kind: BannerKind,
    pub status: BannerStatus,
    /// Address of the uploaded file.
    pub file_url: Option<String>,
    /// Address of the uploaded video.
    pub video_url: Option<String>,
    /// It loads something with `http:` and is never shown on secure pages.
    pub is_insecure: bool,
    pub form: BannerForm,
    pub prepend: String,
    pub append: String,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct BannerItem {
    pub id: i64,
    pub campaign_id: i64,
    pub campaign: String,
    pub advertiser_id: i64,
    pub name: String,
    pub kind: BannerKind,
    pub status: BannerStatus,
    pub width: i32,
    pub height: i32,
    pub weight: i32,
    pub has_rules: bool,
    pub has_caps: bool,
    /// Address of the image, if the banner is one.
    pub image_url: Option<String>,
    pub click_url: String,
    pub updated_at: DateTime<Utc>,
}

fn file_url(app: &App, path: &str) -> Option<String> {
    (!path.is_empty()).then(|| format!("{}/{path}", app.options.files_url))
}

/// What the list shows of a banner. Its code can be large and stays where it is.
#[derive(Debug, DerivePartialModel)]
#[sea_orm(entity = "banner::Entity")]
struct Listed {
    id: i64,
    campaign_id: i64,
    name: String,
    kind: BannerKind,
    status: BannerStatus,
    width: i32,
    height: i32,
    weight: i32,
    file: String,
    image_url: String,
    click_url: String,
    updated_at: DateTime<Utc>,
    rules: Rules,
    total_cap: i32,
    session_cap: i32,
    block_seconds: i32,
}

fn image_url(app: &App, row: &Listed) -> Option<String> {
    match row.kind {
        BannerKind::Image => file_url(app, &row.file),
        BannerKind::ExternalImage => Some(row.image_url.clone()),
        _ => None,
    }
}

#[derive(Debug, Deserialize)]
pub struct Filter {
    campaign_id: Option<i64>,
}

async fn list(
    State(app): State<Arc<App>>,
    actor: Actor,
    Query(filter): Query<Filter>,
) -> Result<Json<Vec<BannerItem>>, Error> {
    let advertisers = match actor.scope {
        Scope::Manager { id } => advertiser::Column::ManagerId.eq(id),
        Scope::Advertiser { id, .. } => advertiser::Column::Id.eq(id),
        _ => return Err(Error::Forbidden),
    };
    let mut campaigns = campaign::Entity::find().inner_join(advertiser::Entity).filter(advertisers);
    if let Some(id) = filter.campaign_id {
        campaigns = campaigns.filter(campaign::Column::Id.eq(id));
    }
    let own = campaigns.clone().select_only().column(campaign::Column::Id).into_query();
    let campaigns = campaigns.all(&app.db).await?;
    let campaigns: HashMap<i64, campaign::Model> =
        campaigns.into_iter().map(|campaign| (campaign.id, campaign)).collect();
    let rows: Vec<Listed> = banner::Entity::find()
        .filter(banner::Column::CampaignId.in_subquery(own))
        .order_by_asc(banner::Column::Name)
        .order_by_asc(banner::Column::Id)
        .into_partial_model()
        .all(&app.db)
        .await?;
    let item = |row: Listed| {
        let campaign = campaigns.get(&row.campaign_id)?;
        Some(BannerItem {
            image_url: image_url(&app, &row),
            has_rules: !row.rules.0.is_empty(),
            has_caps: row.total_cap > 0 || row.session_cap > 0 || row.block_seconds > 0,
            id: row.id,
            campaign_id: campaign.id,
            campaign: campaign.name.clone(),
            advertiser_id: campaign.advertiser_id,
            name: row.name,
            kind: row.kind,
            status: row.status,
            width: row.width,
            height: row.height,
            weight: row.weight,
            click_url: row.click_url,
            updated_at: row.updated_at,
        })
    };
    Ok(Json(rows.into_iter().filter_map(item).collect()))
}

async fn view(app: &App, actor: &Actor, id: i64) -> Result<Json<BannerView>, Error> {
    let row = actor.banner(&app.db, id).await?.row;
    let campaign = actor.campaign(&app.db, row.campaign_id).await?.row;
    let advertiser = actor.advertiser(&app.db, campaign.advertiser_id).await?.row;
    let is_manager = matches!(actor.scope, Scope::Manager { .. });
    let only_manager = |text: String| if is_manager { text } else { String::new() };
    let file = match row.kind {
        BannerKind::Html5 => format!("{}/index.html", row.file),
        _ => row.file.clone(),
    };
    Ok(Json(BannerView {
        id,
        campaign_id: campaign.id,
        campaign: campaign.name,
        advertiser_id: advertiser.id,
        advertiser: advertiser.name,
        kind: row.kind,
        status: row.status,
        file_url: (!row.file.is_empty()).then(|| file_url(app, &file)).flatten(),
        video_url: file_url(app, &row.video_file),
        is_insecure: match row.kind {
            BannerKind::ExternalImage => {
                Creative::Image(ImageSource::Url(row.image_url.clone())).is_insecure()
            }
            BannerKind::Html => Creative::Html(row.html.clone()).is_insecure(),
            _ => false,
        },
        form: BannerForm {
            name: row.name,
            click_url: row.click_url,
            target: row.target,
            alt: row.alt,
            body: row.body,
            image_url: row.image_url,
            html: row.html,
            ad_server: row.ad_server,
            iframe_friendly: row.iframe_friendly,
            width: row.width,
            height: row.height,
            video: row.video.and_then(|video| serde_json::from_value(video).ok()),
            weight: row.weight,
            keywords: row.keywords,
            comments: only_manager(row.comments),
        },
        prepend: only_manager(row.prepend),
        append: only_manager(row.append),
    }))
}

async fn show(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<BannerView>, Error> {
    view(&app, &actor, id).await
}

pub fn subject(row: &banner::Model, owner: Owner) -> Subject {
    Subject { context: "banner", id: row.id, parent_id: Some(row.campaign_id), owner }
}

/// What a banner can have besides its form: an image or an archive, and a video.
#[derive(Debug, Default)]
struct Files<T> {
    file: Option<T>,
    video: Option<T>,
}

/// A form with optional files, sent as `form`, `file` and `video_file` parts. `BannerForm::check`
/// still has to look at it.
async fn read_form<T: serde::de::DeserializeOwned>(
    mut parts: Multipart,
) -> Result<(T, Files<Received>), Error> {
    let malformed = |field: &'static str| {
        move |error: axum::extract::multipart::MultipartError| {
            if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
                return Error::field(field, "The file exceeds the allowed size");
            }
            Error::Malformed(error.body_text())
        }
    };
    let (mut form, mut files, mut permit) = (None, Files { file: None, video: None }, None);
    while let Some(part) = parts.next_field().await.map_err(malformed("file"))? {
        let (field, file) = match part.name() {
            Some("form") => {
                let text = part.text().await.map_err(malformed("form"))?;
                let parsed = serde_json::from_str(&text);
                form = Some(parsed.map_err(|error| Error::Malformed(error.to_string()))?);
                continue;
            }
            Some("file") => ("file", &mut files.file),
            Some("video_file") => ("video_file", &mut files.video),
            _ => continue,
        };
        let permit = match &permit {
            Some(permit) => Permit::clone(permit),
            None => permit.insert(uploads::admit().await?).clone(),
        };
        let content = part.bytes().await.map_err(malformed(field))?;
        *file = (!content.is_empty()).then(|| Received { content: content.to_vec(), permit });
    }
    let form: T = form.ok_or_else(|| Error::Malformed("form is missing".into()))?;
    Ok((form, files))
}

/// Checks the uploaded files that this kind of banner has.
async fn read_files(
    kind: BannerKind,
    form: &BannerForm,
    received: Files<Received>,
) -> Result<Files<Upload>, Error> {
    let image_or_archive = match kind {
        BannerKind::Image => Some(uploads::image as Check),
        BannerKind::Html5 => Some(uploads::html5 as Check),
        BannerKind::VideoOverlay if has_image_overlay(form) => Some(uploads::image as Check),
        _ => None,
    };
    let video = (is_video(kind) && has_uploaded_video(form)).then_some(uploads::video as Check);
    let read = async |field, file: Option<Received>, check: Option<Check>| {
        let Some((file, check)) = file.zip(check) else { return Ok(None) };
        let checked = uploads::check(file, check).await?;
        checked.map(Some).map_err(|message| Error::field(field, message))
    };
    Ok(Files {
        file: read("file", received.file, image_or_archive).await?,
        video: read("video_file", received.video, video).await?,
    })
}

/// Stores a file before the transaction that saves the banner, which must not wait for it.
async fn store(app: &App, upload: Option<Upload>) -> Result<Option<String>, Error> {
    match upload {
        Some(upload) => Ok(Some(upload.store(&app.db, &app.storage).await?)),
        None => Ok(None),
    }
}

fn is_video(kind: BannerKind) -> bool {
    matches!(kind, BannerKind::VideoInline | BannerKind::VideoOverlay)
}

fn has_image_overlay(form: &BannerForm) -> bool {
    form.video.as_ref().is_some_and(|video| video.overlay == Some(Overlay::Image))
}

fn has_uploaded_video(form: &BannerForm) -> bool {
    form.video.as_ref().is_some_and(|video| video.source == VideoSource::Upload)
}

impl BannerForm {
    /// Checks what this kind of banner needs, and drops what it does not have.
    fn check(&mut self, kind: BannerKind, has_file: bool, has_video: bool) -> Result<(), Error> {
        use BannerKind::*;
        if let Some(video) = &mut self.video {
            let others = video.alternatives.iter_mut().map(|file| &mut file.url);
            for url in others.chain([&mut video.wrapped_url, &mut video.file_url]) {
                *url = url.trim().to_owned();
            }
        }
        let mut errors = problems_of(self);
        let mut require = |name: &'static str, is_there: bool| {
            if !is_there {
                errors.add(name, problem("Required"));
            }
        };
        let is_video = is_video(kind);
        match kind {
            Image | Html5 => require("file", has_file),
            ExternalImage => require("image_url", !self.image_url.is_empty()),
            Html => require("html", !self.html.trim().is_empty()),
            Text => require("body", !self.body.trim().is_empty()),
            VideoInline | VideoOverlay => require("video", self.video.is_some()),
        }
        // Without a file there is nothing yet that could have a size.
        if kind == ExternalImage || (matches!(kind, Image | Html5) && has_file) {
            require("width", self.width > 0);
            require("height", self.height > 0);
        }
        if kind == Html && (self.width == 0) != (self.height == 0) {
            require("width", self.width > 0);
            require("height", self.height > 0);
        }
        if has_image_overlay(self) {
            require("file", has_file);
        }
        let is_html_overlay = |video: &Video| video.overlay == Some(Overlay::Html);
        let shows_html = kind == Html || self.video.as_ref().is_some_and(is_html_overlay);
        if is_video && shows_html {
            require("html", !self.html.trim().is_empty());
        }
        if is_video && has_uploaded_video(self) {
            require("video_file", has_video);
        }
        if let Some(video) = self.video.as_ref().filter(|_| is_video) {
            check_video(video, kind, &mut errors);
        }
        if !errors.is_empty() {
            return Err(errors.into());
        }
        self.video = self.video.take().filter(|_| is_video).map(with_source);
        if !shows_html {
            self.html.clear();
            self.ad_server.clear();
            self.iframe_friendly = false;
        }
        if kind != ExternalImage {
            self.image_url.clear();
        }
        if matches!(kind, Text | VideoInline) {
            (self.width, self.height) = (0, 0);
        }
        if kind == Html5 {
            // Uploaded pages never see the page around them.
            self.iframe_friendly = true;
        }
        Ok(())
    }

    fn apply(self, row: &mut banner::ActiveModel, is_manager: bool) {
        row.name = Set(self.name);
        row.click_url = Set(self.click_url);
        row.target = Set(self.target);
        row.alt = Set(self.alt);
        row.body = Set(self.body);
        row.image_url = Set(self.image_url);
        row.html = Set(self.html);
        row.ad_server = Set(self.ad_server);
        row.iframe_friendly = Set(self.iframe_friendly);
        row.width = Set(self.width);
        row.height = Set(self.height);
        row.video = Set(self.video.map(|video| serde_json::json!(video)));
        if is_manager {
            row.weight = Set(self.weight);
            row.keywords = Set(self.keywords);
            row.comments = Set(self.comments);
        }
        row.updated_at = Set(Utc::now());
    }
}

/// Names every field with the group it is in, as the overlay has some of the same name.
fn check_video(video: &Video, kind: BannerKind, errors: &mut ValidationErrors) {
    const REQUIRED: &str = "Required";
    const WEB: &str = "Must start with http:// or https://";
    let is_web = reoxide_core::signing::is_web_address;
    let mut require = |field: Cow<'static, str>, is_right: bool, message: &'static str| {
        if !is_right {
            let problems = ValidationErrorsKind::Field(vec![problem(message)]);
            errors.errors_mut().insert(field, problems);
        }
    };
    let address = |url: &str| if url.is_empty() { REQUIRED } else { WEB };
    let are_web = video.impression_urls.iter().all(|url| is_web(url));
    require("video.impression_urls".into(), are_web, WEB);
    let is_possible = match kind {
        BannerKind::VideoInline => video.source != VideoSource::None,
        // The other ad server would not know about the overlay.
        _ => video.source != VideoSource::Wrapped,
    };
    require("video.source".into(), is_possible, REQUIRED);
    let has_overlay = kind != BannerKind::VideoOverlay || video.overlay.is_some();
    require("video.overlay".into(), has_overlay, REQUIRED);

    let is_known = |media_type: &str| matches!(media_type, "video/mp4" | "video/webm");
    let only = "Only MP4 and WebM videos can be used";
    match video.source {
        VideoSource::None => return,
        VideoSource::Wrapped => {
            let url = &video.wrapped_url;
            require("video.wrapped_url".into(), is_web(url), address(url));
            return;
        }
        VideoSource::Url => {
            let url = &video.file_url;
            require("video.file_url".into(), is_web(url), address(url));
            require("video.media_type".into(), is_known(&video.media_type), only);
        }
        VideoSource::Upload => {}
    }
    for (index, file) in video.alternatives.iter().enumerate() {
        let field = |name: &str| Cow::from(format!("video.alternatives.{index}.{name}"));
        require(field("url"), is_web(&file.url), address(&file.url));
        require(field("media_type"), is_known(&file.media_type), only);
    }
    require("video.duration_seconds".into(), video.duration_seconds > 0, REQUIRED);
    let leads_somewhere = super::accounts::optional_destination(&video.click_url);
    let message = "Must be a complete address, such as https://example.com";
    require("video.click_url".into(), leads_somewhere.is_ok(), message);
}

/// What is left of a video once everything is gone that does not go with its source.
fn with_source(video: Video) -> Video {
    let Video { source, impression_urls, companion_id, overlay, .. } = video;
    match source {
        VideoSource::Wrapped => {
            let wrapped_url = video.wrapped_url;
            Video { source, wrapped_url, impression_urls, ..Video::default() }
        }
        VideoSource::None => {
            Video { source, impression_urls, companion_id, overlay, ..Video::default() }
        }
        VideoSource::Upload => Video {
            wrapped_url: String::new(),
            file_url: String::new(),
            impression_urls,
            overlay,
            ..video
        },
        VideoSource::Url => Video { wrapped_url: String::new(), impression_urls, overlay, ..video },
    }
}

/// Only another banner of the same campaign that is no video can be shown next to the player.
async fn check_companion(
    db: &impl ConnectionTrait,
    campaign: &campaign::Model,
    form: &BannerForm,
) -> Result<(), Error> {
    let Some(id) = form.video.as_ref().and_then(|video| video.companion_id) else {
        return Ok(());
    };
    let companion = banner::Entity::find_by_id(id).one(db).await?;
    let is_possible = companion.is_some_and(|companion| {
        companion.campaign_id == campaign.id
            && !matches!(companion.kind, BannerKind::VideoInline | BannerKind::VideoOverlay)
    });
    if !is_possible || campaign.priority > 0 {
        return Err(Error::field("video.companion", "This companion banner cannot be used"));
    }
    Ok(())
}

/// The file decides the size, unless somebody has chosen another one.
fn take_size(form: &mut BannerForm, kind: BannerKind, upload: &Upload) -> Result<(), Error> {
    if form.width > 0 && form.height > 0 {
        return Ok(());
    }
    if let Some((width, height)) = upload.size {
        (form.width, form.height) = (width, height);
        return Ok(());
    }
    let message = match kind {
        BannerKind::Html5 => {
            "The banner size could not be detected. Enter its width and height in pixels and \
             select the ZIP file again."
        }
        _ => "The size of the image could not be detected. Enter its width and height in pixels.",
    };
    Err(Error::field("file", message))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct NewBanner {
    pub campaign_id: i64,
    pub kind: BannerKind,
    #[serde(flatten)]
    pub form: BannerForm,
}

async fn create(
    State(app): State<Arc<App>>,
    actor: Actor,
    parts: Multipart,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    let (NewBanner { campaign_id, kind, mut form }, files) = read_form(parts).await?;
    if app.snapshot.load().settings.banners.disabled_kinds.contains(&kind) {
        return Err(Error::field("kind", "This type of banner is not allowed"));
    }
    let campaign = actor.campaign(&app.db, campaign_id).await?;
    let uploads = read_files(kind, &form, files).await?;
    if let Some(upload) = &uploads.file {
        take_size(&mut form, kind, upload)?;
    }
    form.check(kind, uploads.file.is_some(), uploads.video.is_some())?;
    check_companion(&app.db, &campaign, &form).await?;
    let file = store(&app, uploads.file).await?;
    let video = store(&app, uploads.video).await?;

    let db = app.db.begin().await?;
    let mut row = banner::ActiveModel {
        campaign_id: Set(campaign_id),
        kind: Set(kind),
        status: Set(BannerStatus::Running),
        ..Default::default()
    };
    form.apply(&mut row, true);
    row.file = Set(file.unwrap_or_default());
    row.video_file = Set(video.unwrap_or_default());
    let row = row.insert(&db).await?;
    links::relink_banner(&db, &row).await?;
    audit::record(&db, &actor, subject(&row, campaign.owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(Created { id: row.id }))
}

async fn update(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    parts: Multipart,
) -> Result<Json<BannerView>, Error> {
    let before = actor.banner(&app.db, id).await?;
    actor.require(Permission::BannerEdit)?;
    let (mut form, files): (BannerForm, _) = read_form(parts).await?;
    let kind = before.kind;
    let uploads = read_files(kind, &form, files).await?;
    if let Some(upload) = &uploads.file {
        take_size(&mut form, kind, upload)?;
    }
    let has_file = uploads.file.is_some() || !before.file.is_empty();
    let has_video = uploads.video.is_some() || !before.video_file.is_empty();
    form.check(kind, has_file, has_video)?;
    let campaign = actor.campaign(&app.db, before.campaign_id).await?;
    check_companion(&app.db, &campaign, &form).await?;
    let file = store(&app, uploads.file).await?;
    let video = store(&app, uploads.video).await?;

    let db = app.db.begin().await?;
    let mut row = before.row.clone().into_active_model();
    if kind == BannerKind::VideoOverlay && !has_image_overlay(&form) {
        row.file = Set(String::new());
    }
    if !has_uploaded_video(&form) {
        row.video_file = Set(String::new());
    }
    form.apply(&mut row, matches!(actor.scope, Scope::Manager { .. }));
    if let Some(file) = file {
        row.file = Set(file);
    }
    if let Some(video) = video {
        row.video_file = Set(video);
    }
    let row = row.update(&db).await?;
    if (row.width, row.height, &row.file) != (before.width, before.height, &before.file) {
        links::relink_banner(&db, &row).await?;
    }
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    view(&app, &actor, id).await
}

async fn delete(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<StatusCode, Error> {
    actor.manager_who_deletes()?;
    let before = actor.banner(&app.db, id).await?;
    // What it was shown until now counts for its campaign, which is looked up when it is stored.
    app.store_counts().await?;
    let db = app.db.begin().await?;
    audit::record(&db, &actor, subject(&before, before.owner), Some(&before.row), None).await?;
    forget_companion(&db, &before.row).await?;
    banner::Entity::delete_by_id(id).exec(&db).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_status(
    State(app): State<Arc<App>>,
    actor: Actor,
    Json(change): Json<StatusChange>,
) -> Result<StatusCode, Error> {
    actor.require(if change.active {
        Permission::BannerActivate
    } else {
        Permission::BannerDeactivate
    })?;
    let db = app.db.begin().await?;
    for id in change.ids {
        let before = actor.banner(&db, id).await?;
        let mut row = before.row.clone().into_active_model();
        let status = if change.active { BannerStatus::Running } else { BannerStatus::Paused };
        row.status = Set(status);
        row.updated_at = Set(Utc::now());
        let row = row.update(&db).await?;
        audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row))
            .await?;
    }
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Clone, Deserialize, Validate, TS)]
#[ts(export)]
pub struct AdvancedBannerForm {
    #[validate(length(max = 100_000))]
    pub prepend: String,
    #[validate(length(max = 100_000))]
    pub append: String,
}

async fn update_advanced(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Valid(form): Valid<AdvancedBannerForm>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let before = actor.banner(&app.db, id).await?;
    let db = app.db.begin().await?;
    let mut row = before.row.clone().into_active_model();
    row.prepend = Set(form.prepend);
    row.append = Set(form.append);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    audit::record(&db, &actor, subject(&row, before.owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(StatusCode::NO_CONTENT)
}

async fn copy(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Json<Created>, Error> {
    actor.manager()?;
    let original = actor.banner(&app.db, id).await?;
    let db = app.db.begin().await?;
    let row = copy_banner(&db, original.row.clone(), original.campaign_id).await?;
    audit::record(&db, &actor, subject(&row, original.owner), None, Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(Json(Created { id: row.id }))
}

#[derive(Debug, Deserialize, TS)]
#[ts(export)]
pub struct MoveBanner {
    pub campaign_id: i64,
}

/// Moves a banner to another campaign, where it is shown in the zones of that campaign.
async fn change_campaign(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
    Json(target): Json<MoveBanner>,
) -> Result<StatusCode, Error> {
    actor.manager()?;
    let before = actor.banner(&app.db, id).await?;
    let owner = actor.campaign(&app.db, target.campaign_id).await?.owner;
    if target.campaign_id == before.campaign_id {
        return Ok(StatusCode::NO_CONTENT);
    }
    // What it was shown until now counts for the old campaign, which is looked up when it is
    // stored.
    app.store_counts().await?;
    let db = app.db.begin().await?;
    banner_zone::Entity::delete_many()
        .filter(banner_zone::Column::BannerId.eq(id))
        .exec(&db)
        .await?;
    forget_companion(&db, &before.row).await?;
    set_companion(&db, before.row.clone(), None).await?;
    let mut row = before.row.clone().into_active_model();
    row.campaign_id = Set(target.campaign_id);
    row.updated_at = Set(Utc::now());
    let row = row.update(&db).await?;
    links::relink_banner(&db, &row).await?;
    audit::record(&db, &actor, subject(&row, owner), Some(&before.row), Some(&row)).await?;
    db.commit().await?;
    app.publish_change().await;
    app.request_priorities().await;
    Ok(StatusCode::NO_CONTENT)
}

/// The banner as a page of its own. Nothing is counted, and its code cannot reach the admin.
async fn preview(
    State(app): State<Arc<App>>,
    actor: Actor,
    Path(id): Path<i64>,
) -> Result<Response, Error> {
    use axum::http::header::CONTENT_SECURITY_POLICY;
    use reoxide_core::render::Placement;
    let row = actor.banner(&app.db, id).await?.row;
    let snapshot = app.snapshot.load_full();
    let ad = snapshot.catalog.ads.get(&id).ok_or(Error::NotFound)?;
    let params = std::collections::HashMap::new();
    let placement = Placement {
        zone_id: 0,
        website_id: 0,
        source: "",
        page_url: "",
        referrer: "",
        target: "_blank",
        outer_click_url: "",
        params: &params,
        with_text: true,
        with_beacon: false,
        log_clicks: false,
        now: Utc::now().timestamp(),
        random: "preview",
        rel: "noopener",
    };
    let addresses = Addresses::of(&app);
    let rendered = addresses.renderer(&app).render(ad, &placement, &row.prepend, &row.append);
    let style = "<style>body{margin:0}</style>";
    let page = tags::document("Preview", style, &rendered.html);
    let mut headers = tags::no_store(tags::HTML);
    headers.insert(CONTENT_SECURITY_POLICY, tags::PREVIEW_SANDBOX);
    Ok((headers, page).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(json: serde_json::Value) -> BannerForm {
        let mut all = serde_json::json!({ "name": "x", "weight": 1 });
        all.as_object_mut().unwrap().extend(json.as_object().unwrap().clone());
        serde_json::from_value(all).unwrap()
    }

    fn problems(kind: BannerKind, json: serde_json::Value) -> Vec<String> {
        let errors = match form(json).check(kind, false, false) {
            Err(Error::Invalid(errors)) => errors,
            other => {
                assert!(other.is_ok(), "{other:?}");
                return Vec::new();
            }
        };
        let mut names: Vec<_> =
            errors.field_errors().into_keys().map(|name| name.into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn every_kind_has_its_own_needs() {
        use BannerKind::*;
        use serde_json::json;
        assert_eq!(problems(Image, json!({})), ["file"]);
        assert_eq!(problems(Html5, json!({})), ["file"]);
        assert_eq!(problems(Image, json!({ "name": "" })), ["file", "name"], "both at once");
        assert_eq!(problems(ExternalImage, json!({})), ["height", "image_url", "width"]);
        assert_eq!(problems(Html, json!({})), ["html"]);
        assert_eq!(problems(Html, json!({ "html": "x", "width": 5 })), ["height"]);
        assert!(problems(Html, json!({ "html": "x" })).is_empty(), "fits any size");
        assert_eq!(problems(Text, json!({})), ["body"]);
        assert_eq!(problems(VideoInline, json!({})), ["video"]);
        let video = |video: serde_json::Value| json!({ "video": video });
        let address = "https://x.example/a.mp4";
        let file = json!({ "source": "url", "file_url": address, "duration_seconds": 5 });
        assert!(problems(VideoInline, video(file.clone())).is_empty());
        assert_eq!(problems(VideoOverlay, video(file)), ["video.overlay"]);
        let wrapped = |url: &str| json!({ "source": "wrapped", "wrapped_url": url });
        assert!(problems(VideoInline, video(wrapped("https://x.example/vast"))).is_empty());
        assert_eq!(problems(VideoInline, video(wrapped("javascript:x"))), ["video.wrapped_url"]);
        assert_eq!(problems(VideoInline, video(wrapped(" "))), ["video.wrapped_url"]);
        assert_eq!(problems(VideoInline, video(json!({}))), ["video.source"]);
        let empty = json!({ "source": "url", "overlay": { "format": "text", "title": "",
            "description": "", "call": "" } });
        for kind in [VideoInline, VideoOverlay] {
            let expected = ["video.duration_seconds", "video.file_url"];
            assert_eq!(problems(kind, video(empty.clone())), expected, "no video without a word");
        }
        let mut foreign = empty;
        foreign["source"] = json!("wrapped");
        foreign["wrapped_url"] = json!("https://x.example/vast");
        assert_eq!(problems(VideoOverlay, video(foreign)), ["video.source"]);
        let wrong = json!({
            "source": "url", "file_url": "ftp://x.example/a.mp4", "click_url": "x", "impression_urls": ["x"],
            "alternatives": [
                { "url": "https://x.example/a.webm", "media_type": "video/webm" },
                { "url": "", "media_type": "video/ogg" },
            ],
        });
        let expected = [
            "video.alternatives.1.media_type",
            "video.alternatives.1.url",
            "video.click_url",
            "video.duration_seconds",
            "video.file_url",
            "video.impression_urls",
        ];
        assert_eq!(problems(VideoInline, video(wrong)), expected);
        let uploaded = json!({ "source": "upload", "file_url": "x" });
        assert_eq!(
            problems(VideoInline, video(uploaded)),
            ["video.duration_seconds", "video_file"]
        );
        let html = json!({ "overlay": { "format": "html" } });
        assert_eq!(problems(VideoOverlay, video(html)), ["html"]);
        let image = json!({ "overlay": { "format": "image" } });
        assert_eq!(problems(VideoOverlay, video(image)), ["file"]);
    }

    #[test]
    fn fields_of_other_kinds_are_dropped() {
        let mut text = form(serde_json::json!({
            "body": "Hello", "html": "<script>", "image_url": "https://x.example/a.png",
            "width": 10, "height": 10, "iframe_friendly": true,
        }));
        text.check(BannerKind::Text, false, false).unwrap();
        assert_eq!((text.width, text.height), (0, 0));
        let dropped = (text.html.as_str(), text.image_url.as_str(), text.iframe_friendly);
        assert_eq!(dropped, ("", "", false));

        let mut video = form(serde_json::json!({ "video": {
            "source": "upload", "file_url": "https://x.example/old.mp4", "duration_seconds": 5,
        } }));
        video.check(BannerKind::VideoInline, false, true).unwrap();
        assert_eq!(video.video.as_ref().unwrap().file_url, "");
        let changed = video.video.as_mut().unwrap();
        changed.source = VideoSource::Wrapped;
        changed.wrapped_url = "https://x.example/vast".into();
        video.check(BannerKind::VideoInline, false, false).unwrap();
        assert_eq!(video.video.unwrap().duration_seconds, 0, "the other ad server has the video");
    }
}
