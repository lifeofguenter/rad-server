//! Work that runs once per operation interval: complete the statistics, start and stop campaigns,
//! and set the priorities for the next interval.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use redis::AsyncCommands;
use reoxide_entity::enums::MaintenanceKind;
use reoxide_entity::maintenance_run;
use sea_orm::sea_query::{Expr, Func, Query, UnionType};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    DatabaseTransaction, DbErr, EntityTrait, IntoActiveModel, ModelTrait, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait, TransactionTrait,
};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::app::{App, PRIORITIES_REQUESTED};
use crate::mail::Mailer;
use crate::maxmind;
use crate::settings::Settings;
use crate::storage::Storage;

pub mod campaigns;
pub mod conversions;
pub mod notices;
pub mod priorities;
pub mod revenue;

use campaigns::Notice;
use notices::{Notifier, is_new_day};

const CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How long the end of the server waits for emails and deleted files.
const PATIENCE: Duration = Duration::from_secs(10);
/// Values of a conversion arrive a moment after it.
const VALUES_ARRIVE_WITHIN: chrono::Duration = chrono::Duration::minutes(1);
/// Any number, as long as nothing else in this database locks it.
const LOCK: i64 = 7_265_110;
/// How often the transaction of a lock is used while it is held. Postgres may end one that is
/// idle for a while (`idle_in_transaction_session_timeout`), and the lock with it.
const KEEP_BUSY: Duration = Duration::from_secs(1);

/// Runs whenever a new operation interval has begun. Only one of several servers does the work.
pub async fn schedule(app: Arc<App>, stop: CancellationToken) {
    // What the next run does not have to wait for.
    let later = TaskTracker::new();
    if app.options.maxmind_account().is_some() {
        // An account the server was started with is tried at once, not after the next interval.
        let starter = app.clone();
        later.spawn(async move {
            if let Err(error) = maxmind::update_if_due(&starter, Utc::now()).await {
                tracing::error!(error = format!("{error:#}"), "there is no GeoIP database yet");
            }
        });
    }
    while stop.run_until_cancelled(tokio::time::sleep(CHECK_INTERVAL)).await.is_some() {
        let now = Utc::now();
        let result = match run_if_due(&app, now).await {
            Ok(None) => priorities_if_requested(&app, now).await,
            Ok(Some(news)) => {
                let sender = app.clone();
                later.spawn(async move {
                    if let Err(error) = news.send(&sender.db, &sender.mailer).await {
                        tracing::error!(%error, "not all emails could be written");
                    }
                });
                let cleaner = app.clone();
                later.spawn(async move {
                    if let Err(error) =
                        delete_unused_files(&cleaner.db, &cleaner.storage, now).await
                    {
                        tracing::error!(%error, "unused files are deleted later");
                    }
                    if let Err(error) = maxmind::update_if_due(&cleaner, now).await {
                        let error = format!("{error:#}");
                        tracing::error!(error, "the GeoIP database stays as it is");
                    }
                });
                Ok(true)
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(true) => app.publish_change().await,
            Ok(false) => {}
            Err(error) => tracing::error!(%error, "maintenance failed and will be repeated"),
        }
    }
    later.close();
    if tokio::time::timeout(PATIENCE, later.wait()).await.is_err() {
        tracing::warn!(left = later.len(), "emails are not sent, or files not deleted");
    }
}

/// Returns what there is to tell people if it was due.
pub async fn run_if_due(app: &App, now: DateTime<Utc>) -> anyhow::Result<Option<News>> {
    let start = Settings::load(&app.db).await?.priority.interval().bounds(now).start;
    // Held until the transaction ends, even if this process dies. Whether the run is done is only
    // known while it is held, as another server may just be finishing it.
    let lock = app.db.begin().await?;
    let is_done = async || anyhow::Ok(last_run(&app.db).await?.is_some_and(|to| to >= start));
    if !try_lock(&lock, LOCK).await? || is_done().await? {
        // Ended at once: a transaction that is only dropped keeps the lock until the pool takes
        // its connection back, and new priorities are set with the same lock right after this.
        lock.rollback().await?;
        return Ok(None);
    }
    let news = holding(&lock, async {
        app.store_counts().await?;
        work(&app.db, now).await
    })
    .await?;
    // The run is recorded as done, so the next one would not tell about it.
    if let Err(error) = lock.commit().await {
        tracing::warn!(%error, "the maintenance lock ended before the run");
    }
    Ok(Some(news))
}

/// Sets new priorities if somebody has changed what they depend on.
pub async fn priorities_if_requested(app: &App, now: DateTime<Utc>) -> anyhow::Result<bool> {
    let mut redis = app.redis.clone();
    if !redis.exists::<_, bool>(PRIORITIES_REQUESTED).await? {
        return Ok(false);
    }
    let lock = app.db.begin().await?;
    if !try_lock(&lock, LOCK).await? {
        return Ok(false);
    }
    // Before the work, so that a change in the meantime asks for another run.
    redis.del::<_, ()>(PRIORITIES_REQUESTED).await?;
    let work = holding(&lock, async {
        app.store_counts().await?;
        let settings = Settings::load(&app.db).await?;
        anyhow::Ok(priorities::update(&app.db, &settings, now).await?)
    });
    if let Err(error) = work.await {
        app.request_priorities().await;
        return Err(error);
    }
    lock.commit().await?;
    Ok(true)
}

/// Takes a lock that is held until the transaction ends, unless another server holds it.
pub(crate) async fn try_lock(db: &impl ConnectionTrait, key: i64) -> Result<bool, DbErr> {
    let lock = Func::cust("pg_try_advisory_xact_lock").arg(key);
    let query = Query::select().expr_as(lock, "locked").to_owned();
    let row = db.query_one(&query).await?;
    row.map_or(Ok(false), |row| row.try_get("", "locked"))
}

/// Does the work of a lock, and keeps its transaction busy meanwhile.
pub(crate) async fn holding<T>(lock: &DatabaseTransaction, work: impl Future<Output = T>) -> T {
    let mut work = std::pin::pin!(work);
    tokio::select! {
        done = &mut work => return done,
        error = keep_busy(lock) => {
            // Another server may now start the same work, which each step has to cope with.
            tracing::warn!(%error, "a lock ended before its work was done");
        }
    }
    work.await
}

/// Uses a transaction now and then, until that fails.
async fn keep_busy(lock: &DatabaseTransaction) -> DbErr {
    let query = Query::select().expr(Expr::val(1)).to_owned();
    loop {
        tokio::time::sleep(KEEP_BUSY).await;
        if let Err(error) = lock.query_one(&query).await {
            return error;
        }
    }
}

async fn last_complete(db: &impl ConnectionTrait) -> Result<Option<maintenance_run::Model>, DbErr> {
    maintenance_run::Entity::find()
        .filter(maintenance_run::Column::Kind.eq(MaintenanceKind::Priority))
        .filter(maintenance_run::Column::UpdatedTo.is_not_null())
        .order_by_desc(maintenance_run::Column::StartedAt)
        .one(db)
        .await
}

/// End of the period that the last complete run covered.
pub async fn last_run(db: &impl ConnectionTrait) -> Result<Option<DateTime<Utc>>, DbErr> {
    Ok(last_complete(db).await?.and_then(|run| run.updated_to))
}

async fn last_started(db: &impl ConnectionTrait) -> Result<Option<DateTime<Utc>>, DbErr> {
    Ok(last_complete(db).await?.map(|run| run.started_at))
}

async fn last_ended(db: &impl ConnectionTrait) -> Result<Option<DateTime<Utc>>, DbErr> {
    Ok(last_complete(db).await?.and_then(|run| run.ended_at))
}

/// What people get emails about after a run.
#[derive(Debug)]
pub struct News {
    settings: Settings,
    changes: Vec<Notice>,
    now: DateTime<Utc>,
    previous: Option<DateTime<Utc>>,
}

impl News {
    pub async fn send(&self, db: &DatabaseConnection, mailer: &Mailer) -> anyhow::Result<()> {
        let Self { settings, changes, now, previous } = self;
        let interval = settings.priority.interval();
        let notifier = Notifier::new(db, mailer, settings).await?;
        notifier.status_changes(changes, *now).await?;
        let since = previous.unwrap_or_else(|| interval.previous_bounds(*now).start);
        notifier.warnings(since, interval.bounds(*now).start).await?;
        if is_new_day(*previous, *now) {
            notifier.reports(*now).await?;
        }
        Ok(())
    }
}

/// Everything that is due at `now`, and then the emails.
pub async fn run(
    db: &DatabaseConnection,
    mailer: &Mailer,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    work(db, now).await?.send(db, mailer).await
}

/// The work without the emails, as delivery must not wait for a mail server. Safe to repeat after
/// a failure: each step only deals with what is still open.
async fn work(db: &DatabaseConnection, now: DateTime<Utc>) -> anyhow::Result<News> {
    let settings = Settings::load(db).await?;
    let start = settings.priority.interval().bounds(now).start;
    let previous = last_run(db).await?;
    let news_since = last_ended(db).await?.unwrap_or(DateTime::UNIX_EPOCH);
    record(db, MaintenanceKind::Statistics, start, async {
        conversions::process(db, &settings, start - VALUES_ARRIVE_WITHIN).await?;
        revenue::calculate(db, &settings, start).await?;
        Ok(campaigns::update(db, now).await?)
    })
    .await?;
    record(db, MaintenanceKind::Priority, start, async {
        priorities::update(db, &settings, now).await?;
        prune(db, now).await?;
        Ok(())
    })
    .await?;
    // Including what a run did that failed afterwards.
    let changes = campaigns::notices(db, news_since).await?;
    Ok(News { settings, changes, now, previous })
}

async fn record<T>(
    db: &DatabaseConnection,
    kind: MaintenanceKind,
    updated_to: DateTime<Utc>,
    work: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    let run = maintenance_run::ActiveModel {
        kind: Set(kind),
        started_at: Set(Utc::now()),
        ..Default::default()
    };
    let run = run.insert(db).await?;
    let result = work.await;
    let mut run = run.into_active_model();
    run.ended_at = Set(Some(Utc::now()));
    match &result {
        Ok(_) => run.updated_to = Set(Some(updated_to)),
        Err(error) => run.error = Set(format!("{error:#}")),
    }
    run.update(db).await?;
    result
}

/// Deletes uploads that no banner has used for a day. Until then pages that are open still show
/// them, and a new banner or a copy that is being saved right now may need them.
pub async fn delete_unused_files(
    db: &DatabaseConnection,
    storage: &Storage,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    use reoxide_entity::{banner, upload};
    use upload::Column::{Path, UnusedSince};
    let files = |column| banner::Entity::find().select_only().column(column).into_query();
    let mut used = files(banner::Column::File);
    used.union(UnionType::All, files(banner::Column::VideoFile));
    let mark = |since: Option<DateTime<Utc>>| {
        let row = upload::ActiveModel { unused_since: Set(since), ..Default::default() };
        upload::Entity::update_many().set(row)
    };
    let is_unused = Path.not_in_subquery(used.clone());
    mark(None).filter(UnusedSince.is_not_null()).filter(Path.in_subquery(used)).exec(db).await?;
    mark(Some(now)).filter(UnusedSince.is_null()).filter(is_unused.clone()).exec(db).await?;
    let unused = upload::Entity::find()
        .filter(UnusedSince.lt(now - chrono::Duration::days(1)))
        .filter(is_unused);
    for found in unused.clone().all(db).await? {
        let db = db.begin().await?;
        // Locked and checked again: if somebody uploads the same file right now, that waits until
        // the old one is gone.
        let same = unused.clone().filter(Path.eq(found.path));
        let Some(row) = same.lock_exclusive().one(&db).await? else { continue };
        storage.delete(&row.path).await?;
        row.delete(&db).await?;
        db.commit().await?;
    }
    Ok(())
}

/// Removes records that are only needed for a while.
async fn prune(db: &DatabaseConnection, now: DateTime<Utc>) -> Result<(), DbErr> {
    use reoxide_entity::{event_log, priority_history, stat_batch};
    let old = now - chrono::Duration::days(8);
    let very_old = now - chrono::Duration::days(100);
    stat_batch::Entity::delete_many()
        .filter(stat_batch::Column::AppliedAt.lt(old))
        .exec(db)
        .await?;
    priority_history::Entity::delete_many()
        .filter(priority_history::Column::IntervalStart.lt(old))
        .exec(db)
        .await?;
    maintenance_run::Entity::delete_many()
        .filter(maintenance_run::Column::StartedAt.lt(very_old))
        .exec(db)
        .await?;
    event_log::Entity::delete_many().filter(event_log::Column::At.lt(very_old)).exec(db).await?;
    Ok(())
}
