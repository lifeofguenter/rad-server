//! What all requests share.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use arc_swap::ArcSwap;
use redis::AsyncCommands;
use redis::aio::ConnectionManager;
use reoxide_core::signing::Signer;
use sea_orm::{ConnectOptions, Database, DatabaseConnection};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use crate::admin::factors::Passkeys;
use crate::catalog::{self, Snapshot};
use crate::counter::{self, Counter};
use crate::delivery::geo::GeoDatabases;
use crate::delivery::hosts::HostNames;
use crate::mail::Mailer;
use crate::maxmind;
use crate::options::Options;
use crate::storage::Storage;
use crate::vault::Vault;

/// Raised whenever something changes that delivery needs to know.
pub const PRIORITIES_REQUESTED: &str = "priorities:requested";
const VERSION: &str = "{reoxide}:version";
const CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// Reload now and then even without a known change.
const CHECKS_PER_RELOAD: u32 = 300;
/// How long a query waits for a connection, including making one: Postgres answers in
/// milliseconds when it can. Without a limit, sqlx waits half a minute.
const DATABASE_PATIENCE: Duration = Duration::from_secs(5);

pub struct App {
    pub options: Options,
    pub db: DatabaseConnection,
    pub redis: ConnectionManager,
    pub snapshot: ArcSwap<Snapshot>,
    /// Loads of the snapshot take turns, so that an older one never replaces a newer one.
    loading: tokio::sync::Mutex<()>,
    pub geo: ArcSwap<GeoDatabases>,
    pub counter: Counter,
    pub signer: Signer,
    pub host_names: HostNames,
    pub storage: Storage,
    pub mailer: Mailer,
    pub vault: Vault,
    /// Only if browsers can use them at the address of the admin.
    pub passkeys: Option<Passkeys>,
    /// Whether an administrator was seen. There is always one from then on.
    pub has_administrator: AtomicBool,
    /// Version of the data that the first snapshot has at least.
    first_version: Option<i64>,
}

impl App {
    /// Connects to the databases and loads everything. The returned task stores counted events and
    /// has to be awaited after closing the counter.
    pub async fn start(options: Options) -> anyhow::Result<(Arc<Self>, JoinHandle<()>)> {
        options.check()?;
        let mut database = ConnectOptions::new(options.database.address()?);
        database.sqlx_logging(false).max_connections(20).acquire_timeout(DATABASE_PATIENCE);
        let db = Database::connect(database).await?;
        let redis = redis::Client::open(options.redis_address()?)?;
        let config = redis::aio::ConnectionManagerConfig::new()
            .set_connection_timeout(Some(Duration::from_secs(2)))
            .set_response_timeout(Some(Duration::from_secs(2)));
        let redis = redis.get_connection_manager_with_config(config).await?;
        let (counter, task) = Counter::start(redis.clone(), db.clone());
        // Before the data, or a change in between would go unnoticed.
        let first_version = redis.clone().get(VERSION).await?;
        crate::delivery::client::prepare();
        let app = Self {
            first_version,
            snapshot: ArcSwap::from_pointee(catalog::load(&db).await?),
            loading: tokio::sync::Mutex::new(()),
            geo: ArcSwap::from_pointee(GeoDatabases::open(&options.geoip_databases, None)),
            signer: Signer::new(options.secret.as_bytes()),
            host_names: HostNames::default(),
            storage: Storage::new(&options.storage)?,
            vault: Vault::new(options.secret.as_bytes()),
            passkeys: Passkeys::at(options.admin_address()),
            has_administrator: AtomicBool::new(false),
            mailer: Mailer::new(options.smtp_address()?.as_deref(), options.admin_address())?
                .with_sender(options.smtp_from.clone()),
            options,
            db,
            redis,
            counter,
        };
        app.refresh_geo().await;
        Ok((Arc::new(app), task))
    }

    pub async fn reload(&self) -> anyhow::Result<()> {
        self.load_snapshot().await?;
        self.refresh_geo().await;
        Ok(())
    }

    /// A load that starts after another has been put in use sees at least as much.
    async fn load_snapshot(&self) -> Result<(), sea_orm::DbErr> {
        let _turn = self.loading.lock().await;
        let snapshot = catalog::load(&self.db).await?;
        self.snapshot.store(Arc::new(snapshot));
        Ok(())
    }

    /// Opens the GeoIP databases again if there are others than before. What is open stays in use
    /// if that fails, and the next reload tries again.
    async fn refresh_geo(&self) {
        let wanted = self.snapshot.load().geo_file.clone();
        let current = self.geo.load();
        if current.downloaded() == wanted && !current.is_outdated() {
            return;
        }
        let downloaded = if wanted.is_empty() {
            None
        } else {
            match maxmind::read(self, &wanted).await {
                Ok(content) => Some((wanted, content)),
                Err(error) => {
                    tracing::error!(%error, "the GeoIP database cannot be loaded");
                    return;
                }
            }
        };
        let paths = self.options.geoip_databases.clone();
        replace_databases(&self.geo, move || GeoDatabases::open(&paths, downloaded)).await;
    }

    /// Tells all servers to reload. They do so on their own after a while if this fails.
    pub async fn publish_change(&self) {
        let raised = self.redis.clone().incr::<_, _, i64>(VERSION, 1).await;
        if let Err(error) = raised {
            tracing::warn!(%error, "other servers learn about the change later");
        }
    }

    /// Moves everything counted so far to the database, for work that cannot wait for the interval.
    pub async fn store_counts(&self) -> anyhow::Result<()> {
        counter::drain(&mut self.redis.clone(), &self.db).await
    }

    /// Asks for new priorities right away, instead of in the next operation interval.
    pub async fn request_priorities(&self) {
        let requested = self.redis.clone().set::<_, _, ()>(PRIORITIES_REQUESTED, 1).await;
        if let Err(error) = requested {
            tracing::warn!(%error, "priorities are worked out in the next interval");
        }
    }

    /// Keeps the snapshot current until the server stops. An old snapshot stays in use as long as
    /// the database cannot be reached.
    pub async fn follow_changes(self: Arc<Self>, stop: CancellationToken) {
        let mut redis = self.redis.clone();
        let mut loaded = self.first_version;
        let mut checks = 0;
        // Reading a GeoIP database from the bucket can take minutes. Changes, such as a campaign
        // that was paused, must not wait for that.
        let mut geo: Option<AbortOnDropHandle<()>> = None;
        while stop.run_until_cancelled(tokio::time::sleep(CHECK_INTERVAL)).await.is_some() {
            checks += 1;
            let version = redis.get(VERSION).await.unwrap_or(loaded);
            if !is_due(version, loaded, checks) {
                continue;
            }
            if let Err(error) = self.load_snapshot().await {
                tracing::error!(%error, "changes cannot be loaded");
                continue;
            }
            (loaded, checks) = (version, 0);
            if geo.as_ref().is_none_or(AbortOnDropHandle::is_finished) {
                let app = self.clone();
                geo = Some(AbortOnDropHandle::new(tokio::spawn(async move {
                    app.refresh_geo().await;
                })));
            }
        }
    }
}

/// Whether the snapshot is loaded again: after a change, and now and then without a known one.
fn is_due(version: Option<i64>, loaded: Option<i64>, checks: u32) -> bool {
    version != loaded || checks >= CHECKS_PER_RELOAD
}

/// Opens GeoIP databases where it may block, and uses them. Keeps those in use if that panics.
async fn replace_databases(
    geo: &ArcSwap<GeoDatabases>,
    open: impl FnOnce() -> GeoDatabases + Send + 'static,
) {
    match tokio::task::spawn_blocking(open).await {
        Ok(databases) => geo.store(Arc::new(databases)),
        Err(error) => tracing::error!(%error, "the GeoIP databases cannot be opened"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn databases_that_cannot_be_opened_leave_those_in_use() {
        let geo = ArcSwap::from_pointee(GeoDatabases::default());
        let in_use = geo.load_full();
        replace_databases(&geo, || panic!("a broken file")).await;
        assert!(Arc::ptr_eq(&in_use, &geo.load_full()));
        replace_databases(&geo, GeoDatabases::default).await;
        assert!(!Arc::ptr_eq(&in_use, &geo.load_full()), "those that open are used");
    }

    #[test]
    fn the_snapshot_is_loaded_after_a_change_and_every_few_minutes() {
        assert!(!is_due(Some(3), Some(3), 1));
        assert!(!is_due(None, None, CHECKS_PER_RELOAD - 1));
        assert!(is_due(Some(4), Some(3), 1));
        assert!(is_due(Some(1), None, 1));
        assert!(is_due(Some(3), Some(3), CHECKS_PER_RELOAD));
    }
}
