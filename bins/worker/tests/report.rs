//! The PDF report of a stored comparison (RF-06), against a real Postgres and S3.

use db::DbError;
use engine::SimplesRegime;
use job_queue::{Job, JobKind};
use rust_decimal_macros::dec;
use serde_json::json;
use uuid::Uuid;
use worker::decision;
use worker::safe_zip::ZipLimits;
use worker::tasks::{TaskRunner, Tasks, comparison, report};

mod common;
use common::env;
use common::reference::*;

async fn compared(env: &common::Env, company_id: Uuid) -> Uuid {
    comparison::run(&env.pool, &january(company_id))
        .await
        .expect("compares")
        .calculation_id
}

#[tokio::test]
async fn job_stores_a_report_that_never_changes() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let calculation = compared(&env, company.id).await;
    let tasks = Tasks {
        pool: env.pool.clone(),
        store: env.store.clone(),
        zip_limits: ZipLimits::default(),
    };
    tasks
        .execute(&Job {
            id: 1,
            kind: JobKind::Report,
            payload: json!({ "calculation_id": calculation }),
            attempts: 1,
        })
        .await
        .expect("runs the job");

    let again = report::run(&env.pool, &env.store, calculation)
        .await
        .expect("renders again");
    assert_eq!(
        again.key,
        format!("reports/{}/{calculation}-d0-v1.pdf", company.id)
    );
    let stored = env.store.get(&again.key).await.expect("stored by the job");
    assert!(stored.starts_with(b"%PDF-"));
    assert!(stored == again.pdf, "same calculation, different bytes");
}

#[tokio::test]
async fn a_decision_gets_its_own_file() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let first = compared(&env, company.id).await;
    let second = compared(&env, company.id).await;
    let decide = async |over, regime| {
        decision::decide(&env.pool, company.id, over, regime, "Ana", "reason")
            .await
            .expect("records")
            .id
    };
    let key = async |calculation| {
        report::run(&env.pool, &env.store, calculation)
            .await
            .expect("renders")
            .key
    };

    let over_first = decide(first, SimplesRegime::Pure).await;
    assert!(
        key(first)
            .await
            .ends_with(&format!("-d{over_first}-v1.pdf"))
    );
    // The decision was not about the second calculation.
    assert!(key(second).await.ends_with("-d0-v1.pdf"));

    // A decision over the second one replaces it for the semester.
    let over_second = decide(second, SimplesRegime::Hybrid).await;
    assert!(key(first).await.ends_with("-d0-v1.pdf"));
    assert!(
        key(second)
            .await
            .ends_with(&format!("-d{over_second}-v1.pdf"))
    );
}

#[tokio::test]
async fn refuses_what_it_cannot_show() {
    let Some(env) = env().await else { return };
    let error = report::run(&env.pool, &env.store, Uuid::new_v4())
        .await
        .expect_err("does not exist");
    let code = error.downcast_ref::<DbError>().map(DbError::code);
    assert_eq!(code, Some("NOT_FOUND"));

    // A calculation from before the report existed, without the fields it shows.
    let company = reference_company(&env).await;
    let old = db::comparison::save_comparison(
        &env.pool,
        &db::comparison::NewCalculation {
            company_id: company.id,
            period_from: date(2090, 1, 1),
            period_to: date(2090, 1, 31),
            rules_version: test_rules().version,
            rules_validated: false,
            engine_version: "0.2.0".into(),
            input: json!({ "rules_on": "2090-01-01" }),
            result: json!({ "recommendation": "Pure", "confidence": "High", "gain": dec!(1) }),
        },
    )
    .await
    .expect("saves");
    let error = report::run(&env.pool, &env.store, old)
        .await
        .expect_err("too old");
    let message = format!("{error:#}");
    assert!(message.contains("made by engine 0.2.0"), "{message}");
    assert!(message.contains("run the comparison again"), "{message}");
}
