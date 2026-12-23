//! Shared setup for integration tests against a real Postgres and S3.
//!
//! Needs `TEST_DATABASE_URL` and `TEST_S3_ENDPOINT`. Without them the tests are skipped,
//! unless `REQUIRE_INTEGRATION_TESTS=1` (set in CI), which turns a missing variable
//! into a failure.

#![allow(dead_code)]

pub mod reference;

use db::PgPool;
use db::companies::Company;
use storage::{BlobStore, S3Config};
use uuid::Uuid;

pub struct Env {
    pub pool: PgPool,
    pub store: BlobStore,
}

pub async fn env() -> Option<Env> {
    let required = std::env::var("REQUIRE_INTEGRATION_TESTS").is_ok_and(|v| v == "1");
    let (Ok(url), Ok(endpoint)) = (
        std::env::var("TEST_DATABASE_URL"),
        std::env::var("TEST_S3_ENDPOINT"),
    ) else {
        assert!(
            !required,
            "TEST_DATABASE_URL and TEST_S3_ENDPOINT are required"
        );
        eprintln!("skipping: TEST_DATABASE_URL / TEST_S3_ENDPOINT not set");
        return None;
    };
    let pool = db::connect(&url).await.expect("connect to Postgres");
    db::migrate(&pool).await.expect("apply migrations");
    let config = S3Config {
        bucket: std::env::var("TEST_S3_BUCKET").unwrap_or_else(|_| "your-own-cfo".into()),
        endpoint: Some(endpoint),
        region: "us-east-1".into(),
        access_key: std::env::var("TEST_S3_ACCESS_KEY").unwrap_or_else(|_| "cfo-dev-access".into()),
        secret_key: std::env::var("TEST_S3_SECRET_KEY").unwrap_or_else(|_| "cfo-dev-secret".into()),
    };
    let store = BlobStore::s3(&config).expect("S3 config");
    Some(Env { pool, store })
}

pub async fn new_company(env: &Env, cnpj: &str) -> Company {
    let office =
        db::companies::find_or_create_office(&env.pool, &format!("Test office {}", Uuid::new_v4()))
            .await
            .expect("office");
    db::companies::upsert_company(&env.pool, office, cnpj, "Test company", "I")
        .await
        .expect("company")
}
