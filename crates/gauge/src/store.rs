//! A bucket or a folder. Both offer the one thing the ledger needs: a write that fails if the
//! object already exists.

use anyhow::{Context, Result, bail};
use futures::{StreamExt, TryStreamExt};
use object_store::{
    Error, ObjectStore, ObjectStoreExt, PutMode, PutPayload, aws::AmazonS3Builder, aws::Checksum,
    local::LocalFileSystem, path::Path,
};
use std::sync::Arc;

/// How many small objects to read at the same time.
const AT_ONCE: usize = 32;

#[derive(Clone)]
pub struct Store {
    inner: Arc<dyn ObjectStore>,
    prefix: String,
    /// What people call this place, for messages.
    pub name: String,
}

impl Store {
    /// Opens `s3://bucket/optional/prefix` or a folder. Credentials and region come from the usual
    /// `AWS_*` environment variables, or from the role of the machine.
    pub fn open(place: &str) -> Result<Self> {
        if let Some(rest) = place.strip_prefix("s3://") {
            let (bucket, prefix) = rest.split_once('/').unwrap_or((rest, ""));
            let store = AmazonS3Builder::from_env()
                .with_bucket_name(bucket)
                // Buckets with Object Lock refuse writes that carry no checksum.
                .with_checksum_algorithm(Checksum::SHA256)
                .build()
                .with_context(|| format!("cannot open {place}"))?;
            return Ok(Store {
                inner: Arc::new(store),
                prefix: prefix.trim_matches('/').to_owned(),
                name: place.trim_end_matches('/').to_owned(),
            });
        }
        if place.contains("://") {
            bail!("{place}: use a folder or s3://bucket/prefix");
        }
        std::fs::create_dir_all(place).with_context(|| format!("cannot open {place}"))?;
        let store =
            LocalFileSystem::new_with_prefix(place).with_context(|| format!("cannot open {place}"))?;
        Ok(Store {
            inner: Arc::new(store),
            prefix: String::new(),
            name: place.trim_end_matches('/').to_owned(),
        })
    }

    /// Creates an object. Returns false, and changes nothing, if it already exists.
    pub async fn create(&self, path: &str, bytes: Vec<u8>) -> Result<bool> {
        let path = Path::from(path);
        match self.inner.put_opts(&path, PutPayload::from(bytes), PutMode::Create.into()).await {
            Ok(_) => Ok(true),
            Err(Error::AlreadyExists { .. }) => Ok(false),
            Err(e) => Err(e).with_context(|| format!("cannot write {path} in {}", self.name)),
        }
    }

    /// Reads an object, or returns `None` if there is no such object.
    pub async fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let path = Path::from(path);
        let found = match self.inner.get(&path).await {
            Ok(found) => found.bytes().await,
            Err(Error::NotFound { .. }) => return Ok(None),
            Err(e) => Err(e),
        };
        let bytes = found.with_context(|| format!("cannot read {path} in {}", self.name))?;
        Ok(Some(bytes.into()))
    }

    /// Reads many objects, a few at a time. The order is kept.
    pub async fn read_all(&self, paths: Vec<String>) -> Result<Vec<Vec<u8>>> {
        futures::stream::iter(paths)
            .map(|path| async move {
                let bytes = self.read(&path).await?;
                bytes.with_context(|| format!("{path} vanished from {}", self.name))
            })
            .buffered(AT_ONCE)
            .try_collect()
            .await
    }

    /// Lists everything below a path, sorted by name.
    pub async fn list(&self, below: &str) -> Result<Vec<String>> {
        self.list_after(below, "").await
    }

    /// The same, but only names that sort after `start`. On S3 the bucket skips the rest itself, so
    /// asking about yesterday costs the same however long the history is.
    pub async fn list_after(&self, below: &str, start: &str) -> Result<Vec<String>> {
        let prefix = Path::from(below);
        let prefix = (!below.is_empty()).then_some(&prefix);
        let found = match start.is_empty() {
            true => self.inner.list(prefix),
            false => self.inner.list_with_offset(prefix, &Path::from(start)),
        };
        let mut paths: Vec<String> = found
            .map_ok(|meta| meta.location.to_string())
            .try_collect()
            .await
            .with_context(|| format!("cannot list {}", self.name))?;
        paths.sort();
        Ok(paths)
    }

    /// Joins a path to the prefix given when the store was opened.
    pub fn path(&self, rest: &str) -> String {
        match self.prefix.is_empty() {
            true => rest.to_owned(),
            false => format!("{}/{rest}", self.prefix),
        }
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }
}
