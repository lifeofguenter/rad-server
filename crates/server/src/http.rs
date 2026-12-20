//! Puts the parts of the server together and runs it.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use redis::AsyncCommands;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::app::App;
use crate::options::{Options, Role, requested_host};
use crate::{admin, delivery, maintenance};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Nothing here belongs into a search engine, and crawlers should neither see nor click ads.
const ROBOTS: &str = "User-agent: *\nDisallow: /\n";

pub fn router(app: Arc<App>) -> Router {
    let roles = &app.options.roles;
    let mut router =
        Router::new().route("/health", get(health)).route("/robots.txt", get(async || ROBOTS));
    if roles.contains(&Role::Delivery) {
        let timeout =
            TimeoutLayer::with_status_code(StatusCode::SERVICE_UNAVAILABLE, REQUEST_TIMEOUT);
        let mut ads = delivery::router().layer(timeout);
        if !app.options.shares_host() {
            ads = ads.layer(middleware::from_fn_with_state(app.clone(), not_for_admin_host));
        }
        router = router.merge(ads);
    }
    if roles.contains(&Role::Admin) {
        router = router.merge(admin::router(&app));
    }
    router.layer(CatchPanicLayer::new()).layer(TraceLayer::new_for_http()).with_state(app)
}

/// Refuses to serve ads on the host of the admin. Their code could use the session there.
async fn not_for_admin_host(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    if app.options.is_admin_host(requested_host(request.headers())) {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

/// Ads are served from memory, so a server stays healthy while a database is away. The answer
/// still says so.
async fn health(State(app): State<Arc<App>>) -> Json<Value> {
    let redis = app.redis.clone().ping::<String>().await.is_ok();
    let database = app.db.ping().await.is_ok();
    Json(json!({ "redis": redis, "database": database }))
}

/// Runs until `stop` is cancelled, then finishes open requests and stores all events.
pub async fn serve(options: Options, stop: CancellationToken) -> anyhow::Result<()> {
    let listener = TcpListener::bind(options.listen).await?;
    serve_on(listener, options, stop).await
}

pub async fn serve_on(
    listener: TcpListener,
    options: Options,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let (app, writer) = App::start(options).await?;
    let follower = tokio::spawn(app.clone().follow_changes(stop.clone()));
    let runs_maintenance = app.options.roles.contains(&Role::Maintenance);
    let jobs = runs_maintenance.then(|| {
        let drainer = tokio::spawn(drain(app.clone(), stop.clone()));
        (drainer, tokio::spawn(maintenance::schedule(app.clone(), stop.clone())))
    });

    if app.options.roles.contains(&Role::Admin) {
        admin::setup::announce(&app).await?;
    }
    tracing::info!(address = %listener.local_addr()?, "ready");
    let service = router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let served =
        axum::serve(listener, service).with_graceful_shutdown(stop.clone().cancelled_owned()).await;

    // Nothing may count events any more once the counter is closed.
    stop.cancel();
    app.counter.close();
    writer.await?;
    follower.await?;
    if let Some((drainer, scheduler)) = jobs {
        drainer.await?;
        scheduler.await?;
    }
    Ok(served?)
}

async fn drain(app: Arc<App>, stop: CancellationToken) {
    let interval = Duration::from_secs(app.options.store_interval);
    while stop.run_until_cancelled(tokio::time::sleep(interval)).await.is_some() {
        if let Err(error) = app.store_counts().await {
            tracing::error!(%error, "statistics are stored later");
        }
    }
}
