//! Uploaded files. They are in an S3 bucket, and browsers load them from a CDN in front of it.
//! This server only writes and deletes them, except for its GeoIP database.

use std::future::ready;
use std::time::Duration;

use anyhow::ensure;
use clap::Args;
use futures_util::{StreamExt, TryStreamExt, stream};
use object_store::aws::{AmazonS3, AmazonS3Builder, AmazonS3ConfigKey};
use object_store::path::Path;
use object_store::{
    Attribute, Attributes, ClientConfigKey, ObjectStore, ObjectStoreExt, PutOptions, RetryConfig,
};

/// Paths contain a hash of the content, so what is behind one never changes.
const FOREVER: &str = "public, max-age=31536000, immutable";
/// How long the transfer of a whole file may take, such as an upload of 100 MB or the GeoIP
/// database. Other requests have half a minute, the default.
const LONGEST_TRANSFER: &str = "10 minutes";

/// The readiness check asks for this. The server names every file it stores with a UUID.
const NEVER_THERE: &str = "healthz";

/// Regions, roles and everything else come from the usual `AWS_*` variables.
#[derive(Debug, Clone, Args)]
pub struct StorageOptions {
    /// Bucket for uploaded files.
    #[arg(long, env = "S3_BUCKET")]
    pub s3_bucket: String,

    /// For storage that is compatible with S3, but not from AWS.
    #[arg(long, env = "AWS_ENDPOINT_URL")]
    pub s3_endpoint: Option<String>,

    /// Not needed if the server has a role.
    #[arg(long, env = "AWS_ACCESS_KEY_ID", requires = "s3_secret_access_key")]
    pub s3_access_key_id: Option<String>,

    #[arg(long, env = "AWS_SECRET_ACCESS_KEY", hide_env_values = true)]
    pub s3_secret_access_key: Option<String>,
}

#[derive(Debug)]
pub struct Storage {
    /// For files.
    transfers: AmazonS3,
    /// For everything else.
    requests: AmazonS3,
}

impl Storage {
    /// Does not connect yet, as ads are served without it.
    pub fn new(options: &StorageOptions) -> object_store::Result<Self> {
        // Somebody is waiting for the answer.
        let retry = RetryConfig {
            max_retries: 3,
            retry_timeout: Duration::from_secs(30),
            ..Default::default()
        };
        let mut builder =
            AmazonS3Builder::from_env().with_bucket_name(&options.s3_bucket).with_retry(retry);
        if let Some(endpoint) = &options.s3_endpoint {
            builder =
                builder.with_endpoint(endpoint).with_allow_http(endpoint.starts_with("http:"));
        }
        if let Some(id) = &options.s3_access_key_id {
            builder = builder.with_access_key_id(id);
        }
        if let Some(secret) = &options.s3_secret_access_key {
            builder = builder.with_secret_access_key(secret);
        }
        let timeout = AmazonS3ConfigKey::Client(ClientConfigKey::Timeout);
        let transfers = builder.clone().with_config(timeout, LONGEST_TRANSFER).build()?;
        Ok(Self { transfers, requests: builder.build()? })
    }

    pub async fn put(
        &self,
        path: &str,
        content_type: String,
        content: Vec<u8>,
    ) -> anyhow::Result<()> {
        let attributes = Attributes::from_iter([
            (Attribute::ContentType, content_type),
            (Attribute::CacheControl, FOREVER.to_owned()),
        ]);
        let options = PutOptions { attributes, ..Default::default() };
        // Unlike `Path::from`, this keeps the name as it is in the archive.
        self.transfers.put_opts(&Path::parse(path)?, content.into(), options).await?;
        Ok(())
    }

    pub async fn get(&self, path: &str) -> anyhow::Result<Vec<u8>> {
        Ok(self.transfers.get(&Path::parse(path)?).await?.bytes().await?.into())
    }

    /// Whether the bucket answers and lets the server in. Asks for a file that is never there,
    /// which costs least.
    pub async fn answers(&self) -> bool {
        let answer = self.requests.head(&Path::from(NEVER_THERE)).await;
        matches!(answer, Ok(_) | Err(object_store::Error::NotFound { .. }))
    }

    /// Does everything once that this server needs to be allowed to do.
    pub async fn check(&self) -> anyhow::Result<()> {
        let path = format!("setup-{}", uuid::Uuid::now_v7());
        self.put(&path, "text/plain".into(), b"test".to_vec()).await?;
        self.delete(&path).await
    }

    /// Deletes a file, or a directory with everything in it.
    pub async fn delete(&self, path: &str) -> anyhow::Result<()> {
        let path = Path::parse(path)?;
        ensure!(!path.is_root(), "this would delete the whole bucket");
        let inside = self.requests.list(Some(&path)).map_ok(|file| file.location);
        let all = stream::once(ready(Ok(path))).chain(inside).boxed();
        self.requests.delete_stream(all).try_for_each(|_| ready(Ok(()))).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, Bytes};
    use axum::http::header::{CONTENT_LENGTH, LAST_MODIFIED};

    use super::*;

    /// A file that takes longer to arrive than other requests may take, as the GeoIP database or an
    /// upload of 100 MB do on a slow link.
    #[tokio::test]
    async fn files_may_take_longer_than_other_requests() {
        let slowly = async || {
            let parts = stream::iter([Duration::ZERO, Duration::from_secs(31)]);
            let parts = parts.then(async |pause| {
                tokio::time::sleep(pause).await;
                Ok::<_, std::io::Error>(Bytes::from_static(b"part"))
            });
            let headers = [(CONTENT_LENGTH, "8"), (LAST_MODIFIED, "Mon, 21 Dec 2026 10:00:00 GMT")];
            (headers, Body::from_stream(parts))
        };
        let router = axum::Router::new().route("/files/geoip", axum::routing::get(slowly));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, router).into_future());
        let storage = Storage::new(&StorageOptions {
            s3_bucket: "files".into(),
            s3_endpoint: Some(endpoint),
            s3_access_key_id: Some("id".into()),
            s3_secret_access_key: Some("secret".into()),
        });
        assert_eq!(storage.unwrap().get("geoip").await.unwrap(), b"partpart");
    }
}
