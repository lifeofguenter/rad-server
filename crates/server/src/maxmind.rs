//! Downloads MaxMind's free database of places, as Revive's GeoIP2 plugin does every night.
//!
//! One server downloads it and puts it into the bucket for all of them. Everybody can read that
//! bucket, but only those with an account may have the database, so it is encrypted there.

use std::io::Read;
use std::time::Duration;

use anyhow::{Context, ensure};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use chrono::{DateTime, TimeDelta, Utc};
use futures_util::TryStreamExt;
use reoxide_entity::setting;
use reqwest::header::LAST_MODIFIED;
use reqwest::{Client, Method, Response};
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, ConnectionTrait, DbErr, EntityTrait, TransactionTrait};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::maintenance::{holding, try_lock};

pub const EDITION: &str = "GeoLite2-City";
/// Its row among the settings, which the others neither show nor change.
const NAME: &str = "maxmind";
/// Several times of what it was in 2026. Both are held in memory.
const MAX_ARCHIVE: usize = 200 * 1024 * 1024;
const MAX_DATABASE: u64 = 400 * 1024 * 1024;
/// Held while a server looks for a newer database, so that servers that start at the same time
/// download it once. MaxMind allows few downloads a day.
const LOCK: i64 = 7_265_111;

/// What an administrator has entered, and what came of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaxMind {
    pub account_id: String,
    /// Encrypted, so that a copy of the database does not give it away.
    pub license_key: String,
    /// Path of the database in the bucket.
    pub file: String,
    /// When it was published, as MaxMind writes it.
    pub published: String,
    pub checked_at: DateTime<Utc>,
    /// Why there was no newer one the last time.
    pub problem: String,
}

/// What whoever entered the account can do something about.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    #[error("MaxMind does not accept this account ID and license key")]
    Account,
    #[error("MaxMind allows no more downloads today")]
    Limit,
}

/// What to show to administrators. Everything else is in the log.
pub fn explain(error: &anyhow::Error) -> String {
    let refusal = error.downcast_ref::<Refusal>().map(ToString::to_string);
    refusal.unwrap_or_else(|| "The database could not be downloaded".into())
}

impl MaxMind {
    pub async fn load(db: &impl ConnectionTrait) -> Result<Self, DbErr> {
        let Some(row) = setting::Entity::find_by_id(NAME).one(db).await? else {
            return Ok(Self::default());
        };
        serde_json::from_value(row.value)
            .map_err(|error| DbErr::Custom(format!("invalid settings of MaxMind: {error}")))
    }

    pub async fn save(&self, db: &impl ConnectionTrait) -> Result<(), DbErr> {
        let value = serde_json::to_value(self).expect("settings are plain data");
        let row = setting::ActiveModel { name: Set(NAME.to_owned()), value: Set(value) };
        let mut known = OnConflict::column(setting::Column::Name);
        known.update_column(setting::Column::Value);
        setting::Entity::insert(row).on_conflict(known).exec_without_returning(db).await?;
        Ok(())
    }

    pub fn is_set(&self) -> bool {
        !self.account_id.is_empty()
    }
}

/// Downloads the database if there is a newer one, and tells all servers about it.
pub async fn update(app: &App, mut maxmind: MaxMind, license_key: &str) -> anyhow::Result<()> {
    // One that was encrypted with another `SECRET` is of no use, so it is downloaded again.
    let is_usable = !maxmind.file.is_empty() && self::license_key(app, &maxmind).is_some();
    let known = if is_usable { &maxmind.published } else { "" };
    let found = download(&app.options.maxmind_url, &maxmind.account_id, license_key, known).await?;
    let old = maxmind.file.clone();
    if let Some((published, database)) = found {
        let vault = app.vault.clone();
        let sealed = tokio::task::spawn_blocking(move || vault.seal(EDITION, &database)).await?;
        maxmind.file = format!("geoip-{}", uuid::Uuid::now_v7());
        maxmind.published = published;
        let media_type = "application/octet-stream".to_owned();
        app.storage.put(&maxmind.file, media_type, sealed).await?;
    }
    maxmind.license_key = BASE64.encode(app.vault.seal(NAME, license_key.as_bytes()));
    maxmind.checked_at = Utc::now();
    maxmind.problem.clear();
    maxmind.save(&app.db).await?;
    app.publish_change().await;
    if !old.is_empty() && old != maxmind.file {
        forget(app, &old).await;
    }
    Ok(())
}

/// What fails here only leaves a file behind.
async fn forget(app: &App, file: &str) {
    if let Err(error) = app.storage.delete(file).await {
        tracing::warn!(%error, file, "the old GeoIP database is still in the bucket");
    }
}

/// Forgets the account, and the database that came with it.
pub async fn remove(app: &App, maxmind: MaxMind) -> Result<(), DbErr> {
    setting::Entity::delete_by_id(NAME).exec(&app.db).await?;
    app.publish_change().await;
    if !maxmind.file.is_empty() {
        forget(app, &maxmind.file).await;
    }
    Ok(())
}

pub fn license_key(app: &App, maxmind: &MaxMind) -> Option<String> {
    let sealed = BASE64.decode(&maxmind.license_key).ok()?;
    String::from_utf8(app.vault.open(NAME, &sealed)?).ok()
}

/// Looks for a newer database once a day, unless another server is doing so right now. What is
/// there stays in use if that fails.
pub async fn update_if_due(app: &App, now: DateTime<Utc>) -> anyhow::Result<()> {
    let lock = app.db.begin().await?;
    if !try_lock(&lock, LOCK).await? {
        return Ok(());
    }
    let result = holding(&lock, look_for_update(app, now)).await;
    // Nothing is written with the lock. A transaction that is only dropped would keep it until
    // the pool takes its connection back, and the next look might find it still taken.
    lock.rollback().await?;
    result
}

async fn look_for_update(app: &App, now: DateTime<Utc>) -> anyhow::Result<()> {
    let mut maxmind = MaxMind::load(&app.db).await?;
    let fixed = app.options.maxmind_account();
    if let Some((id, _)) = fixed
        && maxmind.account_id != id
    {
        // Another account is tried at once. The database is the same for all of them.
        let MaxMind { file, published, .. } = maxmind;
        maxmind = MaxMind { account_id: id.to_owned(), file, published, ..MaxMind::default() };
    }
    if !maxmind.is_set() || now - maxmind.checked_at < TimeDelta::days(1) {
        return Ok(());
    }
    let key = match fixed {
        Some((_, key)) => Ok(key.to_owned()),
        None => license_key(app, &maxmind).context("SECRET has changed, so the key is lost"),
    };
    let result = match key {
        Ok(key) => update(app, maxmind.clone(), &key).await,
        Err(error) => Err(error),
    };
    if let Err(error) = &result {
        maxmind.checked_at = now;
        maxmind.problem = explain(error);
        maxmind.save(&app.db).await?;
    }
    result
}

/// The database, as the servers keep it in memory.
pub async fn read(app: &App, file: &str) -> anyhow::Result<Vec<u8>> {
    let sealed = app.storage.get(file).await?;
    let vault = app.vault.clone();
    let opened = tokio::task::spawn_blocking(move || vault.open(EDITION, &sealed)).await?;
    opened.context("the database in the bucket was written with another SECRET")
}

/// Returns when the database was published, and what is in it. Nothing if that is already known.
async fn download(
    server: &str,
    account_id: &str,
    license_key: &str,
    known: &str,
) -> anyhow::Result<Option<(String, Vec<u8>)>> {
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()?;
    let send = async |method: Method| {
        let url = format!("{server}/geoip/databases/{EDITION}/download?suffix=tar.gz");
        let request = client.request(method, url).basic_auth(account_id, Some(license_key));
        // The address has no secrets in it, but where it leads does.
        let answer = request.send().await.map_err(reqwest::Error::without_url)?;
        accepted(answer)
    };
    // There is a limit for downloads, but not for looking.
    let published = published(&send(Method::HEAD).await?);
    if !published.is_empty() && published == known {
        return Ok(None);
    }
    let answer = send(Method::GET).await?;
    let published = self::published(&answer);
    let mut archive = Vec::new();
    let mut parts = answer.bytes_stream();
    while let Some(part) = parts.try_next().await.map_err(reqwest::Error::without_url)? {
        archive.extend_from_slice(&part);
        ensure!(archive.len() <= MAX_ARCHIVE, "the archive is far too large");
    }
    let database = tokio::task::spawn_blocking(move || unpack(&archive)).await??;
    Ok(Some((published, database)))
}

fn accepted(answer: Response) -> anyhow::Result<Response> {
    match answer.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(Refusal::Account.into()),
        StatusCode::TOO_MANY_REQUESTS => Err(Refusal::Limit.into()),
        _ => Ok(answer.error_for_status().map_err(reqwest::Error::without_url)?),
    }
}

fn published(answer: &Response) -> String {
    let value = answer.headers().get(LAST_MODIFIED).and_then(|value| value.to_str().ok());
    value.unwrap_or_default().to_owned()
}

/// The archive has a folder with the date, and the database and some texts in it.
fn unpack(archive: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in archive.entries()? {
        let entry = entry?;
        if entry.path()?.extension().is_some_and(|extension| extension == "mmdb") {
            let mut database = Vec::new();
            entry.take(MAX_DATABASE + 1).read_to_end(&mut database)?;
            ensure!(database.len() as u64 <= MAX_DATABASE, "the database is far too large");
            // Rather now than when ads depend on it.
            maxminddb::Reader::from_source(database.as_slice())?;
            return Ok(database);
        }
    }
    anyhow::bail!("there is no database in the archive")
}
