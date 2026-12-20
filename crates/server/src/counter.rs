//! Counts impressions, clicks and conversions, exactly once.
//!
//! 1. Requests add their events to a batch in memory and wait for it to be stored.
//! 2. One task per process writes these batches to Redis. A batch carries a sequence number that
//!    Redis remembers, so repeating a write whose answer got lost adds nothing.
//! 3. Once a minute the events collected in Redis are moved to Postgres. The batch id is stored
//!    in the same transaction, so a crash in between does not count anything twice.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use redis::aio::ConnectionManager;
use redis::{AsyncCommands, Script};
use reoxide_entity::enums::{ConversionAction, ConversionStatus};
use reoxide_entity::{
    ad_stat, banner, conversion, conversion_value, stat_batch, tracker, tracker_variable,
    video_stat,
};
use sea_orm::sea_query::{Alias, Expr, ExprTrait, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder, QuerySelect, RuntimeErr, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

// All keys share a hash tag, so that the scripts also work on a Redis cluster.
const COUNTS: &str = "{reoxide}:counts";
const CONVERSIONS: &str = "{reoxide}:conversions";
const BATCHES: &str = "{reoxide}:batches";
/// Conversions that Postgres will never take, as JSON, for whoever looks into it.
const REFUSED: &str = "{reoxide}:refused";
const MOST_REFUSED: isize = 10_000;

/// How long a request waits for its events to be stored. They stay in memory if this passes.
const PATIENCE: Duration = Duration::from_millis(250);
const LONGEST_PAUSE: Duration = Duration::from_secs(5);
const ROWS_PER_INSERT: usize = 1000;
/// How long Redis remembers the last batch of a server.
const REMEMBER_SECONDS: u64 = 30 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Event {
    Request,
    Impression,
    Click,
    /// A video player event, such as `start`.
    Video(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    /// Start of the operation interval, in Unix time.
    pub interval_start: i64,
    pub event: Event,
    /// 0 if no ad was shown.
    pub ad_id: i64,
    /// 0 for ads requested without a zone.
    pub zone_id: i64,
}

impl Key {
    fn encode(&self) -> String {
        let event = match self.event {
            Event::Request => "r",
            Event::Impression => "i",
            Event::Click => "c",
            Event::Video(name) => name,
        };
        format!("{}:{}:{}:{event}", self.interval_start, self.ad_id, self.zone_id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Conversion {
    pub key: Uuid,
    pub tracker_id: i64,
    pub ad_id: i64,
    pub zone_id: i64,
    pub at: DateTime<Utc>,
    pub action: ConversionAction,
    pub action_at: DateTime<Utc>,
    pub window_seconds: i32,
    pub status: ConversionStatus,
    pub ip: String,
    /// Events from before there was anything about the visitor are still stored.
    #[serde(default)]
    pub visitor: Details,
}

/// What helps to tell a real conversion from a made up one.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Details {
    /// Code of the country, if there is a database that knows it.
    pub country: String,
    pub language: String,
    pub host: String,
    pub browser: String,
    pub os: String,
}

/// Values of tracker variables. They arrive after their conversion if a script reads them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Values {
    pub conversion: Uuid,
    pub values: Vec<(i64, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tracked {
    Conversion(Conversion),
    Values(Values),
}

#[derive(Debug, Default, Clone)]
struct Batch {
    counts: HashMap<Key, i64>,
    tracked: Vec<Tracked>,
}

impl Batch {
    fn is_empty(&self) -> bool {
        self.counts.is_empty() && self.tracked.is_empty()
    }
}

#[derive(Default)]
struct Collecting {
    batch: Batch,
    /// Sequence number this batch will get.
    sequence: u64,
    closed: bool,
}

struct Shared {
    collecting: Mutex<Collecting>,
    filled: Notify,
    stored: watch::Sender<u64>,
}

enum Taken {
    Batch(Batch, u64),
    Nothing,
    Closed,
}

impl Shared {
    fn take(&self) -> Taken {
        let mut collecting = self.collecting.lock();
        if collecting.batch.is_empty() {
            return if collecting.closed { Taken::Closed } else { Taken::Nothing };
        }
        collecting.sequence += 1;
        Taken::Batch(std::mem::take(&mut collecting.batch), collecting.sequence - 1)
    }

    fn is_closed(&self) -> bool {
        self.collecting.lock().closed
    }
}

#[derive(Clone)]
pub struct Counter {
    shared: Arc<Shared>,
}

impl Counter {
    /// Starts the task that writes to Redis. It ends after `close`.
    pub fn start(
        redis: ConnectionManager,
        db: DatabaseConnection,
    ) -> (Self, tokio::task::JoinHandle<()>) {
        let shared = Arc::new(Shared {
            collecting: Mutex::new(Collecting { sequence: 1, ..Collecting::default() }),
            filled: Notify::new(),
            stored: watch::Sender::new(0),
        });
        let task = tokio::spawn(write(shared.clone(), redis, db));
        (Self { shared }, task)
    }

    /// Adds events and waits until they are stored.
    pub async fn count(&self, events: impl IntoIterator<Item = Key>) {
        let mut events = events.into_iter().peekable();
        if events.peek().is_none() {
            return;
        }
        self.add(|batch| {
            for key in events {
                *batch.counts.entry(key).or_insert(0) += 1;
            }
        })
        .await;
    }

    pub async fn track(&self, tracked: impl IntoIterator<Item = Tracked>) {
        self.add(|batch| batch.tracked.extend(tracked)).await;
    }

    async fn add(&self, change: impl FnOnce(&mut Batch)) {
        let sequence = {
            let mut collecting = self.shared.collecting.lock();
            change(&mut collecting.batch);
            collecting.sequence
        };
        self.shared.filled.notify_one();
        let mut stored = self.shared.stored.subscribe();
        let waited = tokio::time::timeout(PATIENCE, stored.wait_for(|done| *done >= sequence));
        if waited.await.is_err() {
            tracing::debug!(sequence, "events are stored later");
        }
    }

    /// Stores what is left and ends the writing task. Nothing may be counted afterwards.
    pub fn close(&self) {
        self.shared.collecting.lock().closed = true;
        self.shared.filled.notify_one();
    }
}

async fn write(shared: Arc<Shared>, mut redis: ConnectionManager, db: DatabaseConnection) {
    let server = format!("{{reoxide}}:server:{}", Uuid::new_v4());
    loop {
        let (batch, sequence) = match shared.take() {
            Taken::Batch(batch, sequence) => (batch, sequence),
            Taken::Nothing => {
                shared.filled.notified().await;
                continue;
            }
            Taken::Closed => return,
        };
        let mut pause = Duration::from_millis(20);
        while let Err(error) = push(&mut redis, &server, sequence, &batch).await {
            tracing::error!(%error, sequence, "events cannot be stored in Redis");
            if shared.is_closed() {
                rescue(&db, &server, sequence, &batch).await;
                break;
            }
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
        shared.stored.send_replace(sequence);
    }
}

async fn push(
    redis: &mut ConnectionManager,
    server: &str,
    sequence: u64,
    batch: &Batch,
) -> redis::RedisResult<()> {
    let script = Script::new(
        r"
        if tonumber(redis.call('GET', KEYS[1]) or '0') >= tonumber(ARGV[1]) then return 0 end
        redis.call('SET', KEYS[1], ARGV[1], 'EX', ARGV[2])
        local counts = tonumber(ARGV[3])
        for i = 4, 2 + 2 * counts, 2 do redis.call('HINCRBY', KEYS[2], ARGV[i], ARGV[i + 1]) end
        for i = 4 + 2 * counts, #ARGV do redis.call('RPUSH', KEYS[3], ARGV[i]) end
        return 1
        ",
    );
    let mut call = script.key(server);
    call.key(COUNTS).key(CONVERSIONS);
    call.arg(sequence).arg(REMEMBER_SECONDS).arg(batch.counts.len());
    for (key, count) in &batch.counts {
        call.arg(key.encode()).arg(*count);
    }
    for tracked in &batch.tracked {
        call.arg(encode(tracked));
    }
    call.invoke_async(redis).await
}

/// Redis is gone and the process is ending, so the batch goes straight to Postgres. If Redis did
/// store it and only the answer was lost, this counts the batch twice, which cannot be told apart
/// from here. Losing it would be the more likely mistake.
async fn rescue(db: &DatabaseConnection, server: &str, sequence: u64, batch: &Batch) {
    let counts: HashMap<_, _> =
        batch.counts.iter().map(|(key, count)| (key.encode(), *count)).collect();
    match store(db, Uuid::new_v4(), &counts, &batch.tracked).await {
        Ok(refused) if refused.is_empty() => {}
        Ok(refused) => tracing::error!(?refused, "conversions lost"),
        Err(error) => {
            let tracked = &batch.tracked;
            tracing::error!(%error, server, sequence, ?counts, ?tracked, "events lost");
        }
    }
}

/// Whether Postgres refuses a value itself, such as one that is too large. Trying again is of no
/// use then, unlike with a lost connection, a deadlock or a full disk.
pub fn is_refused(error: &DbErr) -> bool {
    let (DbErr::Exec(RuntimeErr::SqlxError(error)) | DbErr::Query(RuntimeErr::SqlxError(error))) =
        error
    else {
        return false;
    };
    let code = error.as_database_error().and_then(|error| error.code());
    // Data exceptions, violated constraints and exceeded limits.
    code.is_some_and(|code| ["22", "23", "54"].iter().any(|class| code.starts_with(class)))
}

/// Moves the events collected in Redis to Postgres. Any number of servers may do this at once.
pub async fn drain(redis: &mut ConnectionManager, db: &DatabaseConnection) -> anyhow::Result<()> {
    let id = Uuid::now_v7();
    let script = Script::new(
        r"
        local found = 0
        for i = 1, 2 do
            if redis.call('EXISTS', KEYS[i]) == 1 then
                redis.call('RENAME', KEYS[i], KEYS[i + 2])
                found = 1
            end
        end
        if found == 1 then redis.call('SADD', KEYS[5], ARGV[1]) end
        return found
        ",
    );
    let (counts, conversions) = batch_keys(id);
    script
        .key(COUNTS)
        .key(CONVERSIONS)
        .key(counts)
        .key(conversions)
        .key(BATCHES)
        .arg(id.to_string())
        .invoke_async::<i64>(redis)
        .await?;

    // Includes batches that an earlier run, or another server, did not get to finish.
    let mut batches: Vec<String> = redis.smembers(BATCHES).await?;
    batches.sort_unstable();
    for id in batches {
        let id: Uuid = id.parse()?;
        let (counts_key, conversions_key) = batch_keys(id);
        let counts: HashMap<String, i64> = redis.hgetall(&counts_key).await?;
        let found: Vec<String> = redis.lrange(&conversions_key, 0, -1).await?;
        let (mut tracked, mut refused) = (Vec::new(), Vec::new());
        for json in found {
            match serde_json::from_str::<Tracked>(&json) {
                Ok(event) => tracked.push(event),
                Err(error) => {
                    tracing::error!(%error, "a conversion cannot be read");
                    refused.push(json);
                }
            }
        }
        match store(db, id, &counts, &tracked).await {
            Ok(events) => refused.extend(events.iter().map(encode)),
            // The batch stays where it is, but the others must not wait for it.
            Err(error) if is_refused(&error) => {
                tracing::error!(%error, %id, "a batch of events cannot be stored");
                continue;
            }
            Err(error) => return Err(error.into()),
        }
        let mut done = redis::pipe();
        done.atomic();
        if !refused.is_empty() {
            done.rpush(REFUSED, refused).ignore().ltrim(REFUSED, -MOST_REFUSED, -1).ignore();
        }
        done.del(&counts_key).ignore().del(&conversions_key).ignore();
        done.srem(BATCHES, id.to_string()).ignore().query_async::<()>(redis).await?;
    }
    Ok(())
}

fn encode(tracked: &Tracked) -> String {
    serde_json::to_string(tracked).expect("events are plain data")
}

fn batch_keys(id: Uuid) -> (String, String) {
    (format!("{{reoxide}}:batch:{id}:counts"), format!("{{reoxide}}:batch:{id}:conversions"))
}

#[derive(Default)]
struct Row {
    requests: i64,
    impressions: i64,
    clicks: i64,
}

/// Stores a batch, unless that has been done before. Returns the conversions that were refused.
async fn store(
    db: &DatabaseConnection,
    id: Uuid,
    counts: &HashMap<String, i64>,
    tracked: &[Tracked],
) -> Result<Vec<Tracked>, DbErr> {
    match store_batch(db, id, counts, tracked).await {
        Err(error) if is_refused(&error) && !tracked.is_empty() => {}
        result => return result.map(|()| Vec::new()),
    }
    // One of them is enough for Postgres to refuse all, so each gets a transaction of its own.
    // They have a key and cannot be stored twice, should this end before the batch is complete.
    let mut refused = Vec::new();
    for event in tracked {
        let db = db.begin().await?;
        match store_conversions(&db, std::slice::from_ref(event)).await {
            Ok(()) => db.commit().await?,
            Err(error) if is_refused(&error) => {
                tracing::error!(%error, "a conversion cannot be stored");
                db.rollback().await?;
                refused.push(event.clone());
            }
            Err(error) => return Err(error),
        }
    }
    store_batch(db, id, counts, &[]).await?;
    Ok(refused)
}

async fn store_batch(
    db: &DatabaseConnection,
    id: Uuid,
    counts: &HashMap<String, i64>,
    tracked: &[Tracked],
) -> Result<(), DbErr> {
    let mut ads: HashMap<(DateTime<Utc>, i64, i64), Row> = HashMap::new();
    let mut videos = Vec::new();
    for (key, &count) in counts {
        let Some((interval_start, ad_id, zone_id, event)) = decode(key) else {
            tracing::error!(key, count, "unknown event");
            continue;
        };
        if !matches!(event, "r" | "i" | "c") {
            videos.push(video_stat::Model {
                interval_start,
                campaign_id: 0,
                banner_id: ad_id,
                zone_id,
                event: event.to_owned(),
                count,
            });
            continue;
        }
        let row = ads.entry((interval_start, ad_id, zone_id)).or_default();
        match event {
            "r" => row.requests += count,
            "i" => row.impressions += count,
            _ => row.clicks += count,
        }
    }
    // Always in the same order, so that two servers writing at once cannot block each other.
    let mut ads: Vec<_> = ads.into_iter().collect();
    ads.sort_unstable_by_key(|(key, _)| *key);
    videos.sort_unstable_by(|a, b| {
        (a.interval_start, a.banner_id, a.zone_id, &a.event).cmp(&(
            b.interval_start,
            b.banner_id,
            b.zone_id,
            &b.event,
        ))
    });

    let db = db.begin().await?;
    let batch = stat_batch::ActiveModel { id: Set(id), applied_at: Set(Utc::now()) };
    let is_new = stat_batch::Entity::insert(batch)
        .on_conflict(OnConflict::column(stat_batch::Column::Id).do_nothing().to_owned())
        .exec_without_returning(&db)
        .await?
        > 0;
    if !is_new {
        return db.rollback().await;
    }
    let of_ads = ads.iter().map(|((_, ad_id, _), _)| *ad_id);
    let of_videos = videos.iter().map(|video| video.banner_id);
    let campaigns = campaigns_of(&db, of_ads.chain(of_videos)).await?;
    // Blank impressions belong to none.
    let campaign_of = |ad_id: i64| campaigns.get(&ad_id).copied().unwrap_or(0);
    for video in &mut videos {
        video.campaign_id = campaign_of(video.banner_id);
    }
    for rows in ads.chunks(ROWS_PER_INSERT) {
        let rows =
            rows.iter().map(|((interval_start, ad_id, zone_id), row)| ad_stat::ActiveModel {
                interval_start: Set(*interval_start),
                campaign_id: Set(campaign_of(*ad_id)),
                banner_id: Set(*ad_id),
                zone_id: Set(*zone_id),
                requests: Set(row.requests),
                impressions: Set(row.impressions),
                clicks: Set(row.clicks),
                ..Default::default()
            });
        use ad_stat::Column::{
            BannerId, CampaignId, Clicks, Impressions, IntervalStart, Priced, Requests, ZoneId,
        };
        let mut add = OnConflict::columns([IntervalStart, BannerId, ZoneId, CampaignId]);
        for column in [Requests, Impressions, Clicks] {
            add.value(column, sum_with_new(ad_stat::Entity, column));
        }
        add.value(Priced, false);
        ad_stat::Entity::insert_many(rows).on_conflict(add).exec_without_returning(&db).await?;
    }
    for rows in videos.chunks(ROWS_PER_INSERT) {
        use video_stat::Column::{BannerId, CampaignId, Count, Event, IntervalStart, ZoneId};
        let mut add = OnConflict::columns([IntervalStart, BannerId, ZoneId, CampaignId, Event]);
        add.value(Count, sum_with_new(video_stat::Entity, Count));
        let rows = rows.iter().cloned().map(video_stat::ActiveModel::from);
        video_stat::Entity::insert_many(rows).on_conflict(add).exec_without_returning(&db).await?;
    }
    store_conversions(&db, tracked).await?;
    db.commit().await
}

/// The campaigns that ads are in now. One that has been deleted since it was seen belongs to the
/// campaign it was last counted for.
async fn campaigns_of(
    db: &impl ConnectionTrait,
    ads: impl Iterator<Item = i64>,
) -> Result<HashMap<i64, i64>, DbErr> {
    let mut ads: BTreeSet<i64> = ads.filter(|id| *id > 0).collect();
    let rows: Vec<(i64, i64)> = banner::Entity::find()
        .select_only()
        .columns([banner::Column::Id, banner::Column::CampaignId])
        .filter(banner::Column::Id.is_in(ads.iter().copied()))
        .into_tuple()
        .all(db)
        .await?;
    let mut campaigns: HashMap<i64, i64> = rows.into_iter().collect();
    ads.retain(|id| !campaigns.contains_key(id));
    if !ads.is_empty() {
        let rows: Vec<(i64, i64)> = ad_stat::Entity::find()
            .select_only()
            .columns([ad_stat::Column::BannerId, ad_stat::Column::CampaignId])
            .filter(ad_stat::Column::BannerId.is_in(ads))
            .filter(ad_stat::Column::CampaignId.gt(0))
            .group_by(ad_stat::Column::BannerId)
            .group_by(ad_stat::Column::CampaignId)
            .order_by_asc(ad_stat::Column::IntervalStart.max())
            .into_tuple()
            .all(db)
            .await?;
        // The latest comes last.
        campaigns.extend(rows);
    }
    Ok(campaigns)
}

/// The stored value plus the one being inserted.
fn sum_with_new<E: EntityTrait, C: ColumnTrait>(table: E, column: C) -> sea_orm::sea_query::Expr {
    Expr::col((table, column)).add(Expr::col((Alias::new("excluded"), column)))
}

fn decode(key: &str) -> Option<(DateTime<Utc>, i64, i64, &str)> {
    let mut parts = key.splitn(4, ':');
    let interval_start = DateTime::from_timestamp(parts.next()?.parse().ok()?, 0)?;
    Some((interval_start, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?))
}

async fn store_conversions(db: &impl ConnectionTrait, tracked: &[Tracked]) -> Result<(), DbErr> {
    let (mut conversions, mut values) = (Vec::new(), Vec::new());
    for event in tracked {
        match event {
            Tracked::Conversion(conversion) => conversions.push(conversion),
            Tracked::Values(entry) => values.push(entry),
        }
    }
    // A tracker may have been deleted since the event.
    let wanted: BTreeSet<i64> =
        conversions.iter().map(|conversion| conversion.tracker_id).collect();
    let trackers: Vec<i64> = tracker::Entity::find()
        .filter(tracker::Column::Id.is_in(wanted))
        .all(db)
        .await?
        .into_iter()
        .map(|tracker| tracker.id)
        .collect();
    let campaigns = campaigns_of(db, conversions.iter().map(|event| event.ad_id)).await?;
    for conversion in conversions {
        if !trackers.contains(&conversion.tracker_id) {
            continue;
        }
        let row = conversion::ActiveModel {
            key: Set(conversion.key),
            tracker_id: Set(conversion.tracker_id),
            campaign_id: Set(campaigns.get(&conversion.ad_id).copied().unwrap_or(0)),
            banner_id: Set(conversion.ad_id),
            zone_id: Set(conversion.zone_id),
            converted_at: Set(conversion.at),
            action_at: Set(conversion.action_at),
            action: Set(conversion.action),
            window_seconds: Set(conversion.window_seconds),
            status: Set(conversion.status),
            ip: Set(conversion.ip.clone()),
            country: Set(conversion.visitor.country.clone()),
            language: Set(conversion.visitor.language.clone()),
            host: Set(conversion.visitor.host.clone()),
            browser: Set(conversion.visitor.browser.clone()),
            os: Set(conversion.visitor.os.clone()),
            ..Default::default()
        };
        conversion::Entity::insert(row)
            .on_conflict(OnConflict::column(conversion::Column::Key).do_nothing().to_owned())
            .exec_without_returning(db)
            .await?;
    }
    for entry in values {
        let found = conversion::Entity::find()
            .filter(conversion::Column::Key.eq(entry.conversion))
            .one(db)
            .await?;
        // Values that come in once the conversion has been judged would change the outcome.
        let Some(conversion) = found.filter(|conversion| !conversion.processed) else { continue };
        let known: Vec<i64> = tracker_variable::Entity::find()
            .filter(tracker_variable::Column::TrackerId.eq(conversion.tracker_id))
            .all(db)
            .await?
            .into_iter()
            .map(|variable| variable.id)
            .collect();
        for (variable_id, value) in &entry.values {
            if !known.contains(variable_id) {
                continue;
            }
            let row = conversion_value::ActiveModel {
                conversion_id: Set(conversion.id),
                variable_id: Set(*variable_id),
                value: Set(value.clone()),
            };
            use conversion_value::Column::{ConversionId, VariableId};
            conversion_value::Entity::insert(row)
                .on_conflict(
                    OnConflict::columns([ConversionId, VariableId]).do_nothing().to_owned(),
                )
                .exec_without_returning(db)
                .await?;
        }
    }
    Ok(())
}
