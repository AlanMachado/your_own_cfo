//! Runs against a real S3-compatible server (SeaweedFS in docker-compose and CI).
//! Needs `TEST_S3_ENDPOINT`; skipped when absent, unless `REQUIRE_INTEGRATION_TESTS=1`.

use std::time::Duration;

use bytes::Bytes;
use storage::{BlobStore, S3Config};

fn s3_config() -> Option<S3Config> {
    let Ok(endpoint) = std::env::var("TEST_S3_ENDPOINT") else {
        assert!(
            std::env::var("REQUIRE_INTEGRATION_TESTS").is_err(),
            "REQUIRE_INTEGRATION_TESTS is set but TEST_S3_ENDPOINT is missing"
        );
        eprintln!("skipping: TEST_S3_ENDPOINT not set");
        return None;
    };
    Some(S3Config {
        bucket: std::env::var("TEST_S3_BUCKET").unwrap_or_else(|_| "your-own-cfo".into()),
        endpoint: Some(endpoint),
        region: "us-east-1".into(),
        access_key: std::env::var("TEST_S3_ACCESS_KEY").unwrap_or_else(|_| "cfo-dev-access".into()),
        secret_key: std::env::var("TEST_S3_SECRET_KEY").unwrap_or_else(|_| "cfo-dev-secret".into()),
    })
}

#[tokio::test]
async fn round_trip_on_real_s3() {
    let Some(config) = s3_config() else { return };
    let store = BlobStore::s3(&config).expect("s3 backend");
    let key = format!("tests/{}.txt", std::process::id());

    store
        .put(&key, Bytes::from_static(b"hello"))
        .await
        .expect("put");
    assert_eq!(store.size(&key).await.expect("head"), Some(5));
    assert_eq!(
        store.get(&key).await.expect("get"),
        Bytes::from_static(b"hello")
    );
    store.delete(&key).await.expect("delete");
    assert!(!store.exists(&key).await.expect("head"));
}

#[tokio::test]
async fn presigned_url_points_to_the_bucket() {
    let Some(config) = s3_config() else { return };
    let store = BlobStore::s3(&config).expect("s3 backend");
    let url = store
        .presigned_put_url("uploads/test.zip", Duration::from_secs(60))
        .await
        .expect("presign");
    assert!(url.as_str().contains(&config.bucket));
    assert!(url.query().is_some_and(|q| q.contains("X-Amz-Signature")));
}
