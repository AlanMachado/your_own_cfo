//! Regime comparison from stored invoices, against a real Postgres.
//!
//! Uses a test rule set in force only in 2090, so it never meets the development rules
//! (2027) or a real rule set in the same database.

use chrono::{DateTime, FixedOffset, NaiveDate};
use db::PgPool;
use db::documents::{NewCancellation, NewDocument};
use db::rules::{BracketRow, RuleSet};
use engine::{Confidence, Money, Scenario, SimplesRegime};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use uuid::Uuid;
use worker::tasks::comparison::{self, Rbt12Source, RecalculationPayload};

mod common;
use common::{env, new_company};

const COMPANY_CNPJ: &str = "12345678000199";
const CUSTOMER_CNPJ: &str = "98765432000155";
const SUPPLIER_CNPJ: &str = "55555555000191";
const TEST_RULES: &str = "test-2090";

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
}

fn at(day: NaiveDate) -> DateTime<FixedOffset> {
    comparison::day_start(day).expect("valid day") + chrono::Duration::hours(10)
}

fn brl(v: Decimal) -> Money {
    Money::new(v)
}

/// Same numbers as the reference case's rules, valid only in 2090.
fn test_rules() -> RuleSet {
    let bracket = |number, limit, rate, deduction| BracketRow {
        annex: "I".into(),
        number,
        rbt12_limit: limit,
        nominal_rate: rate,
        deduction,
        cbs_share: dec!(0.1533),
        ibs_share: dec!(0.0017),
    };
    RuleSet {
        version: TEST_RULES.into(),
        effective_from: date(2090, 1, 1),
        effective_to: Some(date(2090, 12, 31)),
        cbs_rate: dec!(0.104),
        ibs_rate: dec!(0.001),
        legal_source: "integration tests only".into(),
        validated: false,
        brackets: vec![
            bracket(1, dec!(180000), dec!(0.04), dec!(0)),
            bracket(2, dec!(360000), dec!(0.073), dec!(5940)),
        ],
    }
}

async fn load_test_rules(pool: &PgPool) {
    let json = serde_json::to_string(&test_rules()).expect("serializes");
    comparison::load_rules(pool, &json).await.expect("loads");
}

struct Doc {
    direction: &'static str,
    purpose: &'static str,
    day: NaiveDate,
    total: Decimal,
    cbs: Decimal,
    simples_cbs: Decimal,
    issuer: &'static str,
    issuer_crt: Option<i16>,
    recipient: Option<(&'static str, &'static str)>,
}

async fn insert(pool: &PgPool, company_id: Uuid, doc: &Doc) -> String {
    let access_key = format!("TEST{}", Uuid::new_v4().simple());
    let mut conn = pool.acquire().await.expect("connection");
    let new = NewDocument {
        company_id,
        access_key: access_key.clone(),
        direction: doc.direction,
        doc_type: "nfe55",
        purpose: doc.purpose,
        issued_at: at(doc.day),
        issuer_cnpj: doc.issuer.into(),
        issuer_crt: doc.issuer_crt,
        issuer_ibs_cbs_regime: None,
        recipient_tax_id: doc.recipient.map(|(_, id)| id.to_owned()),
        recipient_kind: doc.recipient.map(|(kind, _)| kind),
        total: doc.total,
        revenue: doc.total,
        icms: dec!(0),
        iss: dec!(0),
        cbs: doc.cbs,
        ibs: dec!(0),
        simples_cbs: doc.simples_cbs,
        simples_ibs: dec!(0),
        cfops: vec!["5102".into()],
        xml_key: format!("xml/test/{access_key}.xml.gz"),
        xml_sha256: "0".repeat(64),
        keep_until: date(2096, 12, 31),
        import_batch_id: None,
    };
    db::documents::insert_document(&mut conn, &new, &[])
        .await
        .expect("inserts");
    access_key
}

fn sale(day: NaiveDate, total: Decimal, recipient: Option<(&'static str, &'static str)>) -> Doc {
    Doc {
        direction: "outbound",
        purpose: "normal",
        day,
        total,
        cbs: dec!(0),
        simples_cbs: dec!(0),
        issuer: COMPANY_CNPJ,
        issuer_crt: Some(1),
        recipient,
    }
}

/// The reference case's month: R$ 5,000 to a standard-regime company, R$ 5,000 to
/// consumers, R$ 6,000 of purchases plus R$ 630 of CBS and IBS on top from a CRT 3 supplier.
async fn reference_month(pool: &PgPool, company_id: Uuid) {
    let day = date(2090, 1, 15);
    insert(
        pool,
        company_id,
        &sale(day, dec!(5000), Some(("cnpj", CUSTOMER_CNPJ))),
    )
    .await;
    insert(pool, company_id, &sale(day, dec!(3000), None)).await;
    insert(
        pool,
        company_id,
        &sale(day, dec!(2000), Some(("cpf", "12345678909"))),
    )
    .await;
    insert(
        pool,
        company_id,
        &Doc {
            direction: "inbound",
            purpose: "normal",
            day,
            total: dec!(6000),
            cbs: dec!(630),
            simples_cbs: dec!(0),
            issuer: SUPPLIER_CNPJ,
            issuer_crt: Some(3),
            recipient: Some(("cnpj", COMPANY_CNPJ)),
        },
    )
    .await;
}

fn january(company_id: Uuid) -> RecalculationPayload {
    RecalculationPayload {
        company_id,
        period_from: date(2090, 1, 1),
        period_to: date(2090, 1, 31),
    }
}

#[tokio::test]
async fn reference_case_from_invoices() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");
    db::comparison::classify_customer(&env.pool, company.id, CUSTOMER_CNPJ, "standard")
        .await
        .expect("classifies");
    reference_month(&env.pool, company.id).await;

    // Left out: a cancelled sale and one outside the period.
    let cancelled = insert(
        &env.pool,
        company.id,
        &sale(date(2090, 1, 20), dec!(999), Some(("cnpj", CUSTOMER_CNPJ))),
    )
    .await;
    let mut conn = env.pool.acquire().await.expect("connection");
    db::documents::insert_cancellation(
        &mut conn,
        &NewCancellation {
            company_id: company.id,
            access_key: cancelled,
            cancelled_at: at(date(2090, 1, 21)),
            xml_key: "xml/test/cancel.xml.gz".into(),
            xml_sha256: "1".repeat(64),
            keep_until: date(2096, 12, 31),
            import_batch_id: None,
        },
    )
    .await
    .expect("cancels");
    insert(
        &env.pool,
        company.id,
        &sale(date(2090, 2, 1), dec!(777), None),
    )
    .await;

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");
    let c = &outcome.comparison;

    // Same cents as the requirements document.
    assert_eq!(
        c.result(SimplesRegime::Pure, Scenario::FinalConsumer),
        Some(brl(dec!(2970.00)))
    );
    assert_eq!(
        c.result(SimplesRegime::Hybrid, Scenario::FinalConsumer),
        Some(brl(dec!(2743.89)))
    );
    assert_eq!(
        c.result(SimplesRegime::Pure, Scenario::B2bStandardRegime),
        Some(brl(dec!(2970.00)))
    );
    assert_eq!(
        c.result(SimplesRegime::Hybrid, Scenario::B2bStandardRegime),
        Some(brl(dec!(3602.10)))
    );
    assert_eq!(
        c.break_even.expect("break-even exists").rounded(4).value(),
        dec!(0.2635)
    );
    assert_eq!(c.b2b_share.value(), dec!(0.5));
    assert_eq!(c.hybrid_result, brl(dec!(3173.00)));
    assert_eq!(c.recommendation, SimplesRegime::Hybrid);
    assert_eq!(c.confidence, Confidence::High);

    let input = &outcome.input;
    assert_eq!(input.rbt12_source, Rbt12Source::Entered);
    assert_eq!(input.aggregation.summary.sales_count, 3);
    assert_eq!(input.aggregation.summary.assumed_standard_count, 0);
    assert_eq!(input.aggregation.input.cbs_ibs_credits, brl(dec!(630)));

    let stored = db::comparison::latest_comparison(&env.pool, company.id)
        .await
        .expect("reads")
        .expect("stored");
    assert_eq!(stored.id, outcome.calculation_id);
    assert_eq!(stored.rules_version, TEST_RULES);
    assert!(!stored.rules_validated);
    assert_eq!(stored.result["hybrid_result"], "3173.00");
}

#[tokio::test]
async fn unclassified_cnpj_lowers_confidence() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");
    reference_month(&env.pool, company.id).await;

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");

    // 2 of 3 sales classified from the invoice itself: below 70% (RN-10).
    assert_eq!(outcome.input.aggregation.summary.assumed_standard_count, 1);
    assert_eq!(outcome.comparison.confidence, Confidence::Low);
}

#[tokio::test]
async fn simples_customer_counts_as_final_consumer() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");
    db::comparison::classify_customer(&env.pool, company.id, CUSTOMER_CNPJ, "simples")
        .await
        .expect("classifies");
    reference_month(&env.pool, company.id).await;

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");

    assert_eq!(
        outcome.input.aggregation.input.sales_to_simples,
        brl(dec!(5000))
    );
    assert_eq!(outcome.comparison.b2b_share.value(), dec!(0));
    assert_eq!(outcome.comparison.recommendation, SimplesRegime::Pure);
}

#[tokio::test]
async fn rbt12_is_computed_from_net_revenue_of_the_legal_window() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    reference_month(&env.pool, company.id).await;
    // Inside the window: 2088-12-01 to 2089-11-30. Outside: the day before and December.
    insert(
        &env.pool,
        company.id,
        &sale(date(2088, 12, 1), dec!(160000), None),
    )
    .await;
    insert(
        &env.pool,
        company.id,
        &sale(date(2089, 11, 30), dec!(50000), None),
    )
    .await;
    insert(
        &env.pool,
        company.id,
        &sale(date(2088, 11, 30), dec!(90000), None),
    )
    .await;

    insert(
        &env.pool,
        company.id,
        &sale(date(2089, 12, 15), dec!(70000), None),
    )
    .await;
    // A return inside the window lowers the revenue.
    insert(
        &env.pool,
        company.id,
        &Doc {
            direction: "inbound",
            purpose: "return",
            ..sale(date(2089, 6, 1), dec!(10000), None)
        },
    )
    .await;

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");

    assert_eq!(outcome.input.rbt12_source, Rbt12Source::Computed);
    assert_eq!(outcome.input.rbt12_invoices, Some(3));
    assert_eq!(outcome.input.aggregation.input.rbt12, brl(dec!(200000)));
    // R$ 200,000 falls into bracket 2: (200,000 × 7.3% − 5,940) ÷ 200,000 = 4.33%.
    // Pure DAS on R$ 10,000 = R$ 433.00, so the pure result is 10,000 − 433 − 6,630.
    assert_eq!(
        outcome
            .comparison
            .result(SimplesRegime::Pure, Scenario::FinalConsumer),
        Some(brl(dec!(2937.00)))
    );
}

#[tokio::test]
async fn returns_and_simples_suppliers_change_the_input() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");
    reference_month(&env.pool, company.id).await;
    let day = date(2090, 1, 25);
    // The business customer sends back R$ 1,000 with its own invoice.
    insert(
        &env.pool,
        company.id,
        &Doc {
            direction: "inbound",
            purpose: "return",
            issuer: CUSTOMER_CNPJ,
            issuer_crt: Some(3),
            ..sale(day, dec!(1000), Some(("cnpj", COMPANY_CNPJ)))
        },
    )
    .await;
    // R$ 1,000 from a pure Simples supplier that owes R$ 6.20 of CBS in the DAS.
    insert(
        &env.pool,
        company.id,
        &Doc {
            direction: "inbound",
            simples_cbs: dec!(6.20),
            issuer: SUPPLIER_CNPJ,
            ..sale(day, dec!(1000), Some(("cnpj", COMPANY_CNPJ)))
        },
    )
    .await;

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");
    let aggregation = &outcome.input.aggregation;

    assert_eq!(aggregation.input.sales_to_standard_regime, brl(dec!(4000)));
    assert_eq!(aggregation.input.cbs_ibs_credits, brl(dec!(636.20)));
    assert_eq!(aggregation.input.purchases_with_credit, brl(dec!(6993.80)));
    assert_eq!(aggregation.summary.sale_returns_count, 1);
    assert_eq!(aggregation.summary.purchases_with_simples_credit_count, 1);
}

#[tokio::test]
async fn period_without_rules_fails() {
    let Some(env) = env().await else { return };
    let company = new_company(&env, COMPANY_CNPJ).await;
    let error = comparison::run(
        &env.pool,
        &RecalculationPayload {
            company_id: company.id,
            period_from: date(2200, 1, 1),
            period_to: date(2200, 1, 31),
        },
    )
    .await
    .expect_err("no rules in 2200");
    assert!(
        error.to_string().contains("no rule set in force"),
        "{error}"
    );
}

#[tokio::test]
async fn overlapping_rule_set_is_refused() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let mut other = test_rules();
    other.version = format!("test-overlap-{}", Uuid::new_v4().simple());
    other.effective_from = date(2090, 6, 1);
    other.effective_to = None;

    let error = db::rules::save_rule_set(&env.pool, &other)
        .await
        .expect_err("overlaps test-2090");
    assert_eq!(error.code(), "RULE_SET_OVERLAP");
}
