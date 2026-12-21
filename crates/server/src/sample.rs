//! Something to look at after `docker compose up`: an advertiser with a campaign and its banners, a
//! website with zones, and a page of that website. Only for trying the server.

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::response::Html;
use axum::routing::get;
use html_escape::encode_text;
use reoxide_entity::enums::{AccountKind, BannerKind, BannerStatus, CampaignStatus, ZoneKind};
use reoxide_entity::{advertiser, banner, campaign, campaign_zone, setting, website, zone};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DbErr, EntityTrait,
    QueryFilter, QueryOrder, TransactionTrait,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::admin::error::Error;
use crate::admin::{accounts, links, tags, uploads};
use crate::app::App;
use crate::http;
use crate::options::Options;

/// Its row among the settings has the id of the website. It stays when the sample is deleted, so
/// that the sample does not come back.
const NAME: &str = "sample";

struct Picture {
    zone: &'static str,
    size: (i32, i32),
    svg: &'static str,
}

const PICTURES: [Picture; 2] = [
    Picture {
        zone: "Leaderboard",
        size: (728, 90),
        svg: include_str!("../assets/sample/728x90.svg"),
    },
    Picture {
        zone: "Medium rectangle",
        size: (300, 250),
        svg: include_str!("../assets/sample/300x250.svg"),
    },
];

/// Creates the sample if there never was one, and shows its page until `stop` is cancelled.
pub async fn serve(options: Options, stop: CancellationToken) -> anyhow::Result<()> {
    let listener = TcpListener::bind(options.listen).await?;
    let (app, writer) = App::start(options).await?;
    let website = create(&app).await?;
    tracing::info!(address = %listener.local_addr()?, "the sample page is ready");
    let served = axum::serve(listener, router(app.clone(), website))
        .with_graceful_shutdown(stop.cancelled_owned())
        .await;
    app.counter.close();
    writer.await?;
    Ok(served?)
}

async fn known(db: &impl ConnectionTrait) -> Result<Option<i64>, DbErr> {
    let row = setting::Entity::find_by_id(NAME).one(db).await?;
    Ok(row.and_then(|row| row.value.as_i64()))
}

/// Returns the website. It belongs to the first manager, which the first administrator gets too.
pub async fn create(app: &App) -> anyhow::Result<i64> {
    if let Some(website) = known(&app.db).await? {
        return Ok(website);
    }
    let mut files = Vec::new();
    for picture in &PICTURES {
        let upload = uploads::image(picture.svg.into()).map_err(anyhow::Error::msg)?;
        files.push(upload.store(&app.db, &app.storage).await?);
    }

    let db = app.db.begin().await?;
    // Somebody may be creating the first administrator, or another sample.
    accounts::lock_administrators(&db).await?;
    if let Some(website) = known(&db).await? {
        return Ok(website);
    }
    let manager = match accounts::first_manager(&db).await? {
        Some(manager) => manager,
        None => accounts::add_default_manager(&db, "").await?,
    };
    let advertiser = advertiser::ActiveModel {
        manager_id: Set(manager.id),
        account_id: Set(accounts::create_account(&db, AccountKind::Advertiser, "Sample").await?.id),
        name: Set("Sample advertiser".into()),
        ..Default::default()
    };
    let advertiser = advertiser.insert(&db).await?;
    let website = website::ActiveModel {
        manager_id: Set(manager.id),
        account_id: Set(accounts::create_account(&db, AccountKind::Website, "Sample").await?.id),
        name: Set("Sample website".into()),
        url: Set("http://localhost".into()),
        ..Default::default()
    };
    let website = website.insert(&db).await?;
    let campaign = campaign::ActiveModel {
        advertiser_id: Set(advertiser.id),
        name: Set("Sample campaign".into()),
        status: Set(CampaignStatus::Running),
        // Remnant, so it is always shown.
        priority: Set(0),
        weight: Set(1),
        ..Default::default()
    };
    let campaign = campaign.insert(&db).await?;
    for (picture, file) in PICTURES.iter().zip(files) {
        let (width, height) = picture.size;
        let zone = zone::ActiveModel {
            website_id: Set(website.id),
            name: Set(picture.zone.into()),
            kind: Set(ZoneKind::Banner),
            width: Set(Some(width)),
            height: Set(Some(height)),
            ..Default::default()
        };
        let zone = zone.insert(&db).await?;
        let link =
            campaign_zone::ActiveModel { campaign_id: Set(campaign.id), zone_id: Set(zone.id) };
        link.insert(&db).await?;
        let banner = banner::ActiveModel {
            campaign_id: Set(campaign.id),
            kind: Set(BannerKind::Image),
            name: Set(format!("Sample banner {width}x{height}")),
            status: Set(BannerStatus::Running),
            file: Set(file),
            width: Set(width),
            height: Set(height),
            weight: Set(1),
            alt: Set("Sample banner".into()),
            click_url: Set("https://example.com/".into()),
            // Like every image from the admin: directly on the page.
            iframe_friendly: Set(false),
            ..Default::default()
        };
        let banner = banner.insert(&db).await?;
        links::relink_banner(&db, &banner).await?;
    }
    let row = setting::ActiveModel { name: Set(NAME.into()), value: Set(website.id.into()) };
    row.insert(&db).await?;
    db.commit().await?;
    app.publish_change().await;
    Ok(website.id)
}

pub fn router(app: Arc<App>, website: i64) -> Router {
    let health = Router::new().route(http::HEALTH, get(http::health)).with_state(app.clone());
    Router::new().route("/", get(page)).with_state((app, website)).merge(health)
}

/// All zones of the website, so whatever is added in the admin can be tried here too.
async fn page(State((app, website)): State<(Arc<App>, i64)>) -> Result<Html<String>, Error> {
    let zones = zone::Entity::find()
        .filter(zone::Column::WebsiteId.eq(website))
        .order_by_asc(zone::Column::Id)
        .all(&app.db)
        .await?;
    let show = |zone: &zone::Model| {
        let name = encode_text(&zone.name);
        format!("<section><h2>{name}</h2>{}</section>", tags::page_code(&app, zone))
    };
    let shown: String = zones.iter().map(show).collect();
    let shown = if shown.is_empty() { "<p>No zones</p>".to_owned() } else { shown };
    let script = tags::page_script(&app);
    Ok(Html(format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta name=\"robots\" content=\"noindex,nofollow\"><title>Sample page</title><style>\
         body{{margin:2rem auto;max-width:62rem;padding:0 1rem;font:1rem/1.5 system-ui,sans-serif}}\
         section{{margin:2rem 0;overflow-x:auto}}h2{{font-size:1rem}}</style>{script}</head>\
         <body><h1>Sample page</h1>{shown}</body></html>"
    )))
}
