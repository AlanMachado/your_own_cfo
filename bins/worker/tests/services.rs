//! Service invoices (national NFS-e) from the ZIP to the comparison, against a real Postgres and
//! S3. The company of the fixtures only sells services.

use std::io::{Cursor, Write};

use bytes::Bytes;
use db::companies::{Company, set_rbt12};
use db::imports::BatchCounters;
use engine::ComparisonWarning;
use rust_decimal_macros::dec;
use worker::safe_zip::ZipLimits;
use worker::tasks::comparison::{self, RecalculationPayload};
use worker::tasks::import;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

mod common;
use common::reference::*;
use common::{Env, env, new_company};

const PROVIDER_CNPJ: &str = "23456789000100";

fn fixture(name: &str) -> String {
    let path = format!(
        "{}/../../fixtures/xml/services/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

async fn import_files(env: &Env, company: &Company, names: &[&str]) -> BatchCounters {
    let files: Vec<_> = names.iter().map(|name| fixture(name)).collect();
    import_contents(env, company, &files).await
}

async fn import_contents(env: &Env, company: &Company, files: &[String]) -> BatchCounters {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (i, content) in files.iter().enumerate() {
        writer
            .start_file(format!("{i}.xml"), SimpleFileOptions::default())
            .expect("start file");
        writer.write_all(content.as_bytes()).expect("write");
    }
    let zip = Bytes::from(writer.finish().expect("finish").into_inner());
    let batch = db::imports::create_batch(&env.pool, company.id)
        .await
        .expect("batch");
    env.store.put(&batch.file_key, zip).await.expect("upload");
    import::run(&env.pool, &env.store, batch.id, ZipLimits::default())
        .await
        .expect("import runs")
}

/// Total of the invoices that count, and how many were cancelled.
async fn stored(env: &Env, company: &Company) -> (rust_decimal::Decimal, usize) {
    let documents = db::documents::list_documents(&env.pool, company.id)
        .await
        .expect("list");
    let cancelled = documents.iter().filter(|d| d.cancelled).count();
    let total = documents
        .iter()
        .filter(|d| !d.cancelled)
        .map(|d| d.total)
        .sum();
    (total, cancelled)
}

#[tokio::test]
async fn services_go_from_the_zip_to_the_comparison() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, PROVIDER_CNPJ).await;
    set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");

    let files = [
        "nfse_cancellation.xml",
        "nfse_v101_cancelled.xml",
        "nfse_v101_consumer.xml",
        "nfse_v101_replaced.xml",
        "nfse_v102_export.xml",
        "nfse_v102_purchase.xml",
        "nfse_v102_purchase_simples.xml",
        "nfse_v102_replacement.xml",
        "nfse_v102_sale.xml",
    ];
    let first = import_files(&env, &company, &files).await;
    assert_eq!(first.errors, []);
    assert_eq!((first.total, first.new_documents), (9, 8));
    assert_eq!(first.cancellations, 1);
    let again = import_files(&env, &company, &files).await;
    assert_eq!((again.new_documents, again.duplicated), (0, 9));

    // March 2027 decides the first semester of 2090, when the test rules are in force.
    let outcome = comparison::run(
        &env.pool,
        &RecalculationPayload {
            company_id: company.id,
            period_from: date(2027, 3, 1),
            period_to: date(2027, 3, 31),
            rules_on: Some(date(2090, 1, 1)),
        },
    )
    .await
    .expect("compares");
    let input = &outcome.input.aggregation.input;
    // 7,500 + 2,000 of the replacement; neither the cancelled nor the replaced one.
    assert_eq!(input.sales_to_standard_regime, brl(dec!(9500)));
    // Issued in April, provided in March.
    assert_eq!(input.sales_to_individuals, brl(dec!(2500)));
    assert_eq!(input.export_sales, brl(dec!(4000)));
    // 102.90 from the standard-regime supplier and 4.68 from the Simples one.
    assert_eq!(input.cbs_ibs_credits, brl(dec!(107.58)));
    assert_eq!(input.purchases_with_credit, brl(dec!(1495.32)));
    assert_eq!(input.purchases_without_credit, brl(dec!(0)));
    assert!(
        outcome
            .comparison
            .warnings
            .contains(&ComparisonWarning::ExportSales)
    );
}

#[tokio::test]
async fn a_replaced_invoice_counts_once_in_any_order() {
    let Some(env) = env().await else { return };
    let (old, new) = ("nfse_v101_replaced.xml", "nfse_v102_replacement.xml");
    for order in [[old, new], [new, old]] {
        let company = new_company(&env, PROVIDER_CNPJ).await;
        for file in order {
            let counters = import_files(&env, &company, &[file]).await;
            assert_eq!((counters.new_documents, counters.cancellations), (1, 0));
        }
        assert_eq!(stored(&env, &company).await, (dec!(2000), 1), "{order:?}");
    }
}

#[tokio::test]
async fn an_individual_supplier_is_stored_without_a_cnpj() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, PROVIDER_CNPJ).await;
    let xml = fixture("nfse_v102_purchase.xml");
    let from_individual = xml.replace(
        "<prest>\n          <CNPJ>55555555000190</CNPJ>",
        "<prest>\n          <CPF>12345678909</CPF>",
    );
    assert_ne!(xml, from_individual);

    let counters = import_contents(&env, &company, &[from_individual]).await;
    assert_eq!(counters.new_documents, 1);
    let march = (date(2027, 3, 1), date(2027, 3, 31));
    let documents = db::comparison::period_documents(&env.pool, company.id, march.0, march.1)
        .await
        .expect("reads");
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].issuer_cnpj, None);
    assert_eq!(documents[0].direction, "inbound");
}

/// Nobody but the provider can be found on an exported service.
#[tokio::test]
async fn an_export_belongs_only_to_its_provider() {
    let Some(env) = env().await else { return };
    let export = ["nfse_v102_export.xml"];
    let provider = new_company(&env, PROVIDER_CNPJ).await;
    let counters = import_files(&env, &provider, &export).await;
    assert_eq!(counters.new_documents, 1);
    let other = new_company(&env, SUPPLIER_CNPJ).await;
    let counters = import_files(&env, &other, &export).await;
    assert_eq!((counters.new_documents, counters.other_cnpj), (0, 1));
}
