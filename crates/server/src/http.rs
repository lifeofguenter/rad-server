//! Puts the parts of the server together and runs it.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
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
/// How long the end of the server waits for open requests, such as an upload. What follows must
/// still fit into the time that is left before the server is killed, often 10 or 30 seconds.
const SHUTDOWN_PATIENCE: Duration = Duration::from_secs(5);
/// Answers as long as the server does, and checks nothing else: a container that fails it is
/// restarted, which does not bring a database back.
pub const LIVENESS: &str = "/healthz/liveness";
/// Tells whether Postgres, Redis and the bucket answer. For monitoring.
pub const READINESS: &str = "/healthz/readiness";
/// How long the readiness check waits for each of them. Ads are served without them.
const HEALTH_PATIENCE: Duration = Duration::from_secs(1);
/// How long the health check of a container waits for the server.
const CHECK_PATIENCE: Duration = Duration::from_secs(5);
/// Nothing here belongs into a search engine, and crawlers should neither see nor click ads.
const ROBOTS: &str = "User-agent: *\nDisallow: /\n";

pub fn router(app: Arc<App>) -> Router {
    let roles = &app.options.roles;
    let mut router = health().route("/robots.txt", get(async || ROBOTS));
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

/// The health checks, which every server of this program answers.
pub(crate) fn health() -> Router<Arc<App>> {
    Router::new().route(LIVENESS, get(async || "ok")).route(READINESS, get(readiness))
}

/// Ads are served from memory, so a server keeps running while a database is away. This still
/// says so, without waiting long for one that does not answer.
async fn readiness(State(app): State<Arc<App>>) -> (StatusCode, Json<Value>) {
    let mut redis = app.redis.clone();
    let (redis, database, storage) = tokio::join!(
        answers(async move { redis.ping::<String>().await.is_ok() }),
        answers(async { app.db.ping().await.is_ok() }),
        answers(app.storage.answers()),
    );
    let status = if [redis, database, storage].contains(&false) {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::OK
    };
    (status, Json(json!({ "redis": redis, "database": database, "storage": storage })))
}

/// Whether a check succeeds in time.
async fn answers(check: impl Future<Output = bool>) -> bool {
    tokio::time::timeout(HEALTH_PATIENCE, check).await.unwrap_or(false)
}

/// Fails unless the server that listens on `listen` answers on this computer. The image has no
/// shell and no curl, so its health check runs this. Ads are served while the databases are away,
/// so only the server has to answer.
pub async fn check_health(listen: SocketAddr) -> anyhow::Result<()> {
    let url = format!("http://{}{LIVENESS}", on_this_computer(listen));
    let client = reqwest::Client::builder().timeout(CHECK_PATIENCE).build()?;
    client.get(url).send().await?.error_for_status()?;
    Ok(())
}

/// Where a server that listens on all addresses is reached from the same computer.
fn on_this_computer(listen: SocketAddr) -> SocketAddr {
    let ip = match listen.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    SocketAddr::new(ip, listen.port())
}

/// Runs until `stop` is cancelled, then finishes open requests for a few seconds and stores all
/// events.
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
    let server =
        axum::serve(listener, service).with_graceful_shutdown(stop.clone().cancelled_owned());
    let deadline = async {
        stop.cancelled().await;
        tokio::time::sleep(SHUTDOWN_PATIENCE).await;
    };
    let served = tokio::select! {
        served = server => served,
        () = deadline => {
            // The events in memory must reach a database before the server is killed. What these
            // requests count once the counter is closed is logged as lost.
            tracing::warn!("requests that are still open are cut off");
            Ok(())
        }
    };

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_on_all_addresses_is_checked_on_this_computer() {
        let address = |text: &str| text.parse::<SocketAddr>().unwrap();
        assert_eq!(on_this_computer(address("0.0.0.0:8080")), address("127.0.0.1:8080"));
        assert_eq!(on_this_computer(address("[::]:8080")), address("[::1]:8080"));
        assert_eq!(on_this_computer(address("10.0.0.5:8080")), address("10.0.0.5:8080"));
        assert_eq!(on_this_computer(address("[fd00::5]:8080")), address("[fd00::5]:8080"));
    }
}
