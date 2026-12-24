//! Object storage (S3-compatible): uploaded ZIPs, original XMLs and PDF reports.
//!
//! Production uses Supabase Storage; local development and CI use SeaweedFS.
//! Both speak the S3 protocol, so the same [`BlobStore::s3`] backend serves both.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use object_store::aws::{AmazonS3, AmazonS3Builder};
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::signer::{Method, Signer};
use object_store::{Attribute, Attributes, ObjectStore, ObjectStoreExt, PutOptions, PutPayload};
use thiserror::Error;
use url::Url;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("object not found: {0}")]
    NotFound(String),

    #[error("operation not supported by this backend: {0}")]
    Unsupported(&'static str),

    #[error("invalid storage configuration: {0}")]
    Config(String),

    #[error("storage error: {0}")]
    Backend(#[from] object_store::Error),
}

impl StorageError {
    /// Stable code, used in logs and import summaries.
    pub fn code(&self) -> &'static str {
        match self {
            StorageError::NotFound(_) => "OBJECT_NOT_FOUND",
            StorageError::Unsupported(_) => "STORAGE_UNSUPPORTED",
            StorageError::Config(_) => "STORAGE_CONFIG",
            StorageError::Backend(_) => "STORAGE_ERROR",
        }
    }
}

/// S3 connection settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct S3Config {
    pub bucket: String,
    /// `None` = AWS itself; otherwise e.g. `http://localhost:8333` (SeaweedFS).
    pub endpoint: Option<String>,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
}

impl S3Config {
    /// Reads `STORAGE_BUCKET`, `S3_ENDPOINT`, `S3_REGION`, `S3_ACCESS_KEY` and `S3_SECRET_KEY`.
    pub fn from_env() -> Result<Self, StorageError> {
        let required = |name: &str| {
            std::env::var(name).map_err(|_| StorageError::Config(format!("set {name}")))
        };
        Ok(S3Config {
            bucket: std::env::var("STORAGE_BUCKET").unwrap_or_else(|_| "your-own-cfo".into()),
            endpoint: std::env::var("S3_ENDPOINT").ok().filter(|e| !e.is_empty()),
            region: std::env::var("S3_REGION").unwrap_or_else(|_| "us-east-1".into()),
            access_key: required("S3_ACCESS_KEY")?,
            secret_key: required("S3_SECRET_KEY")?,
        })
    }
}

#[derive(Clone, Debug)]
pub struct BlobStore {
    store: Arc<dyn ObjectStore>,
    signer: Option<Arc<AmazonS3>>,
}

impl BlobStore {
    /// S3-compatible backend (SeaweedFS, Supabase Storage, AWS).
    pub fn s3(config: &S3Config) -> Result<Self, StorageError> {
        let mut builder = AmazonS3Builder::new()
            .with_bucket_name(&config.bucket)
            .with_region(&config.region)
            .with_access_key_id(&config.access_key)
            .with_secret_access_key(&config.secret_key);
        if let Some(endpoint) = &config.endpoint {
            builder = builder
                .with_endpoint(endpoint)
                .with_allow_http(endpoint.starts_with("http://"))
                .with_virtual_hosted_style_request(false);
        }
        let s3 = Arc::new(builder.build()?);
        Ok(BlobStore {
            store: s3.clone(),
            signer: Some(s3),
        })
    }

    /// In-memory backend for unit tests. Cannot create pre-signed URLs.
    pub fn in_memory() -> Self {
        BlobStore {
            store: Arc::new(InMemory::new()),
            signer: None,
        }
    }

    pub async fn put(&self, key: &str, bytes: Bytes) -> Result<(), StorageError> {
        self.store
            .put(&Path::from(key), PutPayload::from_bytes(bytes))
            .await?;
        Ok(())
    }

    /// Stores an object that a browser will open, so it needs its content type.
    pub async fn put_as(
        &self,
        key: &str,
        bytes: Bytes,
        content_type: &'static str,
    ) -> Result<(), StorageError> {
        let options = PutOptions {
            attributes: Attributes::from_iter([(Attribute::ContentType, content_type)]),
            ..PutOptions::default()
        };
        self.store
            .put_opts(&Path::from(key), PutPayload::from_bytes(bytes), options)
            .await?;
        Ok(())
    }

    pub async fn get(&self, key: &str) -> Result<Bytes, StorageError> {
        match self.store.get(&Path::from(key)).await {
            Ok(result) => Ok(result.bytes().await?),
            Err(object_store::Error::NotFound { .. }) => Err(StorageError::NotFound(key.into())),
            Err(e) => Err(e.into()),
        }
    }

    /// Object size in bytes, or `None` when it does not exist.
    pub async fn size(&self, key: &str) -> Result<Option<u64>, StorageError> {
        match self.store.head(&Path::from(key)).await {
            Ok(meta) => Ok(Some(meta.size)),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        Ok(self.size(key).await?.is_some())
    }

    pub async fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.store.delete(&Path::from(key)).await?;
        Ok(())
    }

    /// Temporary URL that lets a browser upload straight to storage, without the API in between.
    pub async fn presigned_put_url(
        &self,
        key: &str,
        expires_in: Duration,
    ) -> Result<Url, StorageError> {
        self.presigned_url(Method::PUT, key, expires_in).await
    }

    /// Temporary URL to download one object. Whoever has it can read the file until it expires.
    pub async fn presigned_get_url(
        &self,
        key: &str,
        expires_in: Duration,
    ) -> Result<Url, StorageError> {
        self.presigned_url(Method::GET, key, expires_in).await
    }

    async fn presigned_url(
        &self,
        method: Method,
        key: &str,
        expires_in: Duration,
    ) -> Result<Url, StorageError> {
        let signer = self
            .signer
            .as_ref()
            .ok_or(StorageError::Unsupported("pre-signed URLs"))?;
        Ok(signer
            .signed_url(method, &Path::from(key), expires_in)
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stores_reads_and_deletes() {
        let store = BlobStore::in_memory();
        assert_eq!(store.size("xml/a.xml.gz").await.expect("head"), None);

        store
            .put("xml/a.xml.gz", Bytes::from_static(b"content"))
            .await
            .expect("put");
        assert_eq!(store.size("xml/a.xml.gz").await.expect("head"), Some(7));
        assert_eq!(
            store.get("xml/a.xml.gz").await.expect("get"),
            Bytes::from_static(b"content")
        );

        store.delete("xml/a.xml.gz").await.expect("delete");
        assert!(!store.exists("xml/a.xml.gz").await.expect("head"));
    }

    #[tokio::test]
    async fn missing_object_is_not_found() {
        let error = BlobStore::in_memory()
            .get("missing")
            .await
            .expect_err("not found");
        assert_eq!(error.code(), "OBJECT_NOT_FOUND");
    }

    #[tokio::test]
    async fn memory_backend_cannot_presign() {
        let error = BlobStore::in_memory()
            .presigned_put_url("uploads/x.zip", Duration::from_secs(60))
            .await
            .expect_err("unsupported");
        assert_eq!(error.code(), "STORAGE_UNSUPPORTED");
    }
}
