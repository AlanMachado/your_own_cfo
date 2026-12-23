//! Import against a real Postgres and a real S3 (SeaweedFS locally and in CI).
//!
//! Needs `TEST_DATABASE_URL` and `TEST_S3_ENDPOINT`. Without them the tests are skipped,
//! unless `REQUIRE_INTEGRATION_TESTS=1` (set in CI), which turns a missing variable
//! into a failure. Every test creates its own office and company, so tests do not
//! interfere with each other or with data from earlier runs.

use std::io::{Cursor, Write};

use bytes::Bytes;
use db::companies::Company;
use db::imports::BatchCounters;
use worker::safe_zip::ZipLimits;

mod common;
use common::{Env, env, new_company};
use worker::tasks::import;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Issuer of the synthetic fixtures.
const ISSUER_CNPJ: &str = "12345678000199";
/// A company that appears in no fixture.
const UNRELATED_CNPJ: &str = "11111111000191";
const NFE55_KEY: &str = "23270112345678000199550010000000011000000010";

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/../../fixtures/xml/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

fn build_zip(files: &[(&str, Vec<u8>)]) -> Bytes {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .expect("start file");
        writer.write_all(content).expect("write");
    }
    Bytes::from(writer.finish().expect("finish").into_inner())
}

/// Uploads the ZIP as a new batch, imports it and returns the final counters and status.
async fn import_zip(env: &Env, company: &Company, zip: Bytes) -> (BatchCounters, String) {
    let batch = db::imports::create_batch(&env.pool, company.id)
        .await
        .expect("batch");
    env.store.put(&batch.file_key, zip).await.expect("upload");
    let counters = import::run(&env.pool, &env.store, batch.id, ZipLimits::default())
        .await
        .expect("import runs");
    let status = db::imports::get_batch(&env.pool, batch.id)
        .await
        .expect("batch")
        .status;
    (counters, status)
}

fn mixed_zip() -> Bytes {
    build_zip(&[
        (
            "notas/nfe55_authorized.xml",
            fixture("nfe55_authorized.xml"),
        ),
        (
            "notas/nfce65_authorized.xml",
            fixture("nfce65_authorized.xml"),
        ),
        (
            "notas/nfe_cancellation.xml",
            fixture("nfe_cancellation.xml"),
        ),
        (
            "notas/nfe55_unauthorized.xml",
            fixture("nfe55_unauthorized.xml"),
        ),
        ("notas/cte.xml", fixture("cte.xml")),
        ("notas/nfse_national.xml", fixture("nfse_national.xml")),
        ("notas/danfe.pdf", b"%PDF-1.7 synthetic".to_vec()),
        ("__MACOSX/notas/._nfe55_authorized.xml", b"junk".to_vec()),
    ])
}

#[tokio::test]
async fn imports_mixed_zip() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, ISSUER_CNPJ).await;

    let (counters, status) = import_zip(&env, &company, mixed_zip()).await;

    assert_eq!(status, "done");
    assert_eq!(counters.total, 7, "macOS clutter is not counted");
    assert_eq!(counters.new_documents, 2);
    assert_eq!(counters.cancellations, 1);
    assert_eq!(counters.failed, 3);
    assert_eq!(counters.ignored, 1);
    assert_eq!(counters.duplicated, 0);
    assert_eq!(counters.other_cnpj, 0);
    let mut codes: Vec<&str> = counters.errors.iter().map(|e| e.code.as_str()).collect();
    codes.sort_unstable();
    assert_eq!(
        codes,
        ["NOT_AUTHORIZED", "NOT_IMPLEMENTED", "UNSUPPORTED_TYPE"]
    );

    let documents = db::documents::list_documents(&env.pool, company.id)
        .await
        .expect("list");
    assert_eq!(documents.len(), 2);
    let nfe = documents
        .iter()
        .find(|d| d.access_key == NFE55_KEY)
        .expect("NF-e 55 stored");
    assert!(nfe.cancelled, "cancellation in the same ZIP applies");
    assert_eq!(nfe.direction, "outbound");
    assert_eq!(nfe.installments, 2);
    assert_eq!(nfe.keep_until.to_string(), "2032-12-31");
    let day = |text: &str| text.parse().expect("timestamp");
    let stored = db::comparison::period_documents(
        &env.pool,
        company.id,
        day("2027-01-01T00:00:00-03:00"),
        day("2027-02-01T00:00:00-03:00"),
    )
    .await
    .expect("reads");
    assert_eq!(stored.len(), 1, "the cancelled invoice is left out");
    assert_eq!(stored[0].cfops, ["5102"]);
    assert_eq!(stored[0].cfop_revenues, [stored[0].revenue]);
    assert!(
        env.store.exists(&nfe.xml_key).await.expect("head"),
        "original XML kept in storage"
    );
}

#[tokio::test]
async fn reimport_is_idempotent() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, ISSUER_CNPJ).await;

    import_zip(&env, &company, mixed_zip()).await;
    let (counters, status) = import_zip(&env, &company, mixed_zip()).await;

    assert_eq!(status, "done");
    assert_eq!(counters.new_documents, 0);
    assert_eq!(counters.cancellations, 0);
    assert_eq!(counters.duplicated, 3);
    let documents = db::documents::list_documents(&env.pool, company.id)
        .await
        .expect("list");
    assert_eq!(documents.len(), 2);
    let nfe = documents
        .iter()
        .find(|d| d.access_key == NFE55_KEY)
        .expect("NF-e 55 stored");
    assert_eq!(nfe.installments, 2, "installments are not duplicated");
}

#[tokio::test]
async fn cancellation_before_the_invoice_still_applies() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, ISSUER_CNPJ).await;

    let (first, _) = import_zip(
        &env,
        &company,
        build_zip(&[("c.xml", fixture("nfe_cancellation.xml"))]),
    )
    .await;
    assert_eq!(first.cancellations, 1);

    let (second, _) = import_zip(
        &env,
        &company,
        build_zip(&[("n.xml", fixture("nfe55_authorized.xml"))]),
    )
    .await;
    assert_eq!(second.new_documents, 1);

    let documents = db::documents::list_documents(&env.pool, company.id)
        .await
        .expect("list");
    assert!(documents[0].cancelled);
}

#[tokio::test]
async fn invoice_of_another_company_is_not_stored() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, UNRELATED_CNPJ).await;

    let (counters, status) = import_zip(
        &env,
        &company,
        build_zip(&[("n.xml", fixture("nfe55_authorized.xml"))]),
    )
    .await;

    assert_eq!(status, "done");
    assert_eq!(counters.other_cnpj, 1);
    assert_eq!(counters.new_documents, 0);
    let documents = db::documents::list_documents(&env.pool, company.id)
        .await
        .expect("list");
    assert!(documents.is_empty());
}

#[tokio::test]
async fn invalid_zip_fails_the_batch_without_retry() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, ISSUER_CNPJ).await;

    let (counters, status) =
        import_zip(&env, &company, Bytes::from_static(b"definitely not a zip")).await;

    assert_eq!(status, "failed");
    assert_eq!(counters.errors[0].code, "INVALID_ZIP");
}
