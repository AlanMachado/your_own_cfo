//! Regime comparison from stored invoices, against a real Postgres.
//!
//! Uses a test rule set in force only in 2090, so it never meets the development rules
//! (2027) or a real rule set in the same database.

use chrono::{DateTime, FixedOffset, NaiveDate};
use db::PgPool;
use db::documents::{NewCancellation, NewDocument};
use db::rules::{BracketRow, RuleSet};
use engine::{
    Confidence, ConfidenceReason, Fraction, HybridBase, Money, Rbt12Source, RecommendationReason,
    SaleCfop, SaleCfops, Scenario, SettingSource, SimplesRegime,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use uuid::Uuid;
use worker::settings::{self, company_scope, office_scope};
use worker::tasks::comparison::{self, RecalculationPayload};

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
        icms_iss_share: Some(dec!(0.34)),
    };
    RuleSet {
        version: TEST_RULES.into(),
        effective_from: date(2090, 1, 1),
        effective_to: Some(date(2090, 12, 31)),
        cbs_rate: dec!(0.104),
        ibs_rate: dec!(0.001),
        legal_source: "integration tests only".into(),
        validated: false,
        test_rates: false,
        brackets: vec![
            bracket(1, dec!(180000), dec!(0.04), dec!(0)),
            bracket(2, dec!(360000), dec!(0.073), dec!(5940)),
        ],
    }
}

/// The year before the rules start, with CBS and IBS only shown on invoices.
fn test_rates_2089() -> RuleSet {
    RuleSet {
        version: "test-2089-rates".into(),
        effective_from: date(2089, 1, 1),
        effective_to: Some(date(2089, 12, 31)),
        cbs_rate: dec!(0.009),
        ibs_rate: dec!(0.001),
        test_rates: true,
        brackets: Vec::new(),
        ..test_rules()
    }
}

async fn load_test_rules(pool: &PgPool) {
    for set in [test_rules(), test_rates_2089()] {
        let json = serde_json::to_string(&set).expect("serializes");
        comparison::load_rules(pool, &json).await.expect("loads");
    }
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
    cfop: &'static str,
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
        pis: dec!(0),
        cofins: dec!(0),
        cbs_ibs_informed: !doc.cbs.is_zero(),
        revenue_by_cfop: vec![(doc.cfop.into(), doc.total)],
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
        cfop: "5102",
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
            cfop: "5102",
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
        rules_on: None,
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
    // The sales match the RBT12 and every buyer is classified, but one month is not a year.
    assert_eq!(c.confidence, Confidence::Medium);
    assert_eq!(c.confidence_reasons, [ConfidenceReason::ShortPeriod]);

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
    assert!(
        outcome
            .comparison
            .confidence_reasons
            .contains(&ConfidenceReason::ManyUnclassifiedSales)
    );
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
    // The month is only 60% of this RBT12, but both come from the same invoices.
    assert!(
        !outcome
            .comparison
            .confidence_reasons
            .contains(&ConfidenceReason::MissingSales)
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
            rules_on: None,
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

/// A company with the reference month, whose customer is confirmed as standard regime.
async fn reference_company(env: &common::Env) -> db::companies::Company {
    load_test_rules(&env.pool).await;
    let company = new_company(env, COMPANY_CNPJ).await;
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(120000)))
        .await
        .expect("rbt12");
    reference_month(&env.pool, company.id).await;
    company
}

#[tokio::test]
async fn company_setting_overrides_the_office_and_old_calculations_stay() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    let company = reference_company(&env).await;
    let gain = |value| Some(brl(value));

    // Hybrid earns R$ 203.00 in the month, R$ 2,436.00 in a year.
    settings::change(pool, office_scope(&company), "Ana", "office policy", |s| {
        s.minimum_annual_gain = gain(dec!(3000));
        s.hybrid_base = Some(HybridBase::FullAmount);
    })
    .await
    .expect("changes")
    .expect("something changed");
    let by_office = comparison::run(pool, &january(company.id))
        .await
        .expect("compares");
    assert_eq!(by_office.comparison.recommendation, SimplesRegime::Pure);
    assert_eq!(
        by_office.comparison.recommendation_reason,
        RecommendationReason::GainBelowMinimum
    );
    assert_eq!(
        by_office.input.settings.sources.minimum_annual_gain,
        SettingSource::Office
    );

    settings::change(
        pool,
        company_scope(&company),
        "Bruno",
        "client asked",
        |s| {
            s.minimum_annual_gain = gain(dec!(1000));
        },
    )
    .await
    .expect("changes");
    let by_company = comparison::run(pool, &january(company.id))
        .await
        .expect("compares");
    assert_eq!(by_company.comparison.recommendation, SimplesRegime::Hybrid);
    let sources = by_company.input.settings.sources;
    assert_eq!(sources.minimum_annual_gain, SettingSource::Company);
    assert_eq!(sources.hybrid_base, SettingSource::Office);
    assert_eq!(sources.sale_cfops, SettingSource::System);

    // Both calculations keep the settings they used.
    let stored = db::comparison::latest_comparison(pool, company.id)
        .await
        .expect("reads")
        .expect("stored");
    assert_eq!(
        stored.input["settings"]["values"]["minimum_annual_gain"],
        "1000"
    );
    assert_eq!(
        by_office.input.settings.values.minimum_annual_gain,
        brl(dec!(3000))
    );

    // Going back to the office's choice is also a recorded change.
    settings::change(pool, company_scope(&company), "Bruno", "mistake", |s| {
        s.minimum_annual_gain = None;
    })
    .await
    .expect("changes");
    let effective = settings::effective(pool, &company).await.expect("reads");
    assert_eq!(effective.values.minimum_annual_gain, brl(dec!(3000)));
    let history = settings::history(pool, company_scope(&company))
        .await
        .expect("reads");
    let reasons: Vec<&str> = history.iter().map(|h| h.reason.as_str()).collect();
    assert_eq!(reasons, ["mistake", "client asked"]);
    assert_eq!(history[1].changed_by, "Bruno");
}

#[tokio::test]
async fn missing_sales_follow_the_accountant_setting() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    let company = reference_company(&env).await;
    // The month brings R$ 120,000 to a year: half of what the accountant typed.
    db::companies::set_rbt12(pool, company.id, Some(dec!(240000)))
        .await
        .expect("rbt12");

    let by_default = comparison::run(pool, &january(company.id))
        .await
        .expect("compares");
    assert_eq!(by_default.comparison.confidence, Confidence::Low);
    assert!(
        by_default
            .comparison
            .confidence_reasons
            .contains(&ConfidenceReason::MissingSales)
    );

    for (scope, percent, missing, source) in [
        (office_scope(&company), 40, false, SettingSource::Office),
        (company_scope(&company), 60, true, SettingSource::Company),
        (company_scope(&company), 0, false, SettingSource::Company),
    ] {
        settings::change(pool, scope, "Ana", "seasonal company", |s| {
            s.minimum_sales_coverage = Some(Fraction::percent(percent));
        })
        .await
        .expect("changes")
        .expect("something changed");
        let outcome = comparison::run(pool, &january(company.id))
            .await
            .expect("compares");
        let reasons = &outcome.comparison.confidence_reasons;
        assert_eq!(
            reasons.contains(&ConfidenceReason::MissingSales),
            missing,
            "{percent}%"
        );
        let sources = outcome.input.settings.sources;
        assert_eq!(sources.minimum_sales_coverage, source);
        // The result itself does not depend on the confidence.
        assert_eq!(
            outcome.comparison.hybrid_result,
            by_default.comparison.hybrid_result
        );
    }
}

#[tokio::test]
async fn office_settings_reach_its_companies_only() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    let first = new_company(&env, COMPANY_CNPJ).await;
    let sibling = db::companies::upsert_company(pool, first.office_id, CUSTOMER_CNPJ, "Other", "I")
        .await
        .expect("company");
    let stranger = new_company(&env, COMPANY_CNPJ).await;
    settings::change(pool, office_scope(&first), "Ana", "office policy", |s| {
        s.hybrid_base = Some(HybridBase::ExcludingIcmsIss);
    })
    .await
    .expect("changes");

    for (company, expected) in [
        (&first, HybridBase::ExcludingIcmsIss),
        (&sibling, HybridBase::ExcludingIcmsIss),
        (&stranger, HybridBase::FullAmount),
    ] {
        let effective = settings::effective(pool, company).await.expect("reads");
        assert_eq!(effective.values.hybrid_base, expected);
    }

    // The database itself refuses a company under another office.
    let mut conn = pool.acquire().await.expect("connection");
    let crossed = db::settings::SettingsScope {
        office_id: stranger.office_id,
        company_id: Some(first.id),
    };
    db::settings::append(&mut conn, crossed, &serde_json::json!({}), "x", "y")
        .await
        .expect_err("company of another office");
}

#[tokio::test]
async fn settings_changes_are_checked_and_never_lost() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    let company = new_company(&env, COMPANY_CNPJ).await;
    let scope = company_scope(&company);

    settings::change(pool, scope, "Ana", "  ", |s| {
        s.sale_cfops = Some(SaleCfops::All);
    })
    .await
    .expect_err("no reason");
    settings::change(pool, scope, "Ana", "negative", |s| {
        s.minimum_annual_gain = Some(brl(dec!(-1)));
    })
    .await
    .expect_err("invalid value");
    let unchanged = settings::change(pool, scope, "Ana", "nothing", |_| {})
        .await
        .expect("accepted");
    assert_eq!(unchanged, None);
    assert!(
        settings::history(pool, scope)
            .await
            .expect("reads")
            .is_empty()
    );

    // Two people change different settings at the same time: both changes survive.
    let (a, b) = tokio::join!(
        settings::change(pool, scope, "Ana", "base", |s| {
            s.hybrid_base = Some(HybridBase::ExcludingIcmsIss);
        }),
        settings::change(pool, scope, "Bruno", "gain", |s| {
            s.minimum_annual_gain = Some(brl(dec!(500)));
        }),
    );
    a.expect("changes");
    b.expect("changes");
    let chosen = settings::chosen(pool, scope).await.expect("reads");
    assert_eq!(chosen.hybrid_base, Some(HybridBase::ExcludingIcmsIss));
    assert_eq!(chosen.minimum_annual_gain, Some(brl(dec!(500))));
}

#[tokio::test]
async fn cfop_setting_applies_to_sales_and_to_the_rbt12() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    load_test_rules(pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    reference_month(pool, company.id).await;
    // A shipment for repair in the month, and one inside the RBT12 window.
    for (day, total) in [
        (date(2090, 1, 20), dec!(8000)),
        (date(2089, 5, 10), dec!(90000)),
    ] {
        let shipment = Doc {
            cfop: "5915",
            ..sale(day, total, None)
        };
        insert(pool, company.id, &shipment).await;
    }
    insert(
        pool,
        company.id,
        &sale(date(2089, 5, 11), dec!(60000), None),
    )
    .await;

    let everything = comparison::run(pool, &january(company.id))
        .await
        .expect("compares");
    let input = &everything.input.aggregation.input;
    assert_eq!(input.sales_to_individuals, brl(dec!(13000)));
    assert_eq!(input.rbt12, brl(dec!(150000)));

    settings::change(pool, company_scope(&company), "Ana", "real sales", |s| {
        s.sale_cfops = Some(SaleCfops::Only(
            ["5102", "6102"]
                .map(|c| SaleCfop::try_from(c.to_owned()).expect("CFOP"))
                .into(),
        ));
    })
    .await
    .expect("changes");
    let filtered = comparison::run(pool, &january(company.id))
        .await
        .expect("compares");
    let aggregation = &filtered.input.aggregation;
    assert_eq!(aggregation.input.sales_to_individuals, brl(dec!(5000)));
    assert_eq!(aggregation.input.rbt12, brl(dec!(60000)));
    assert_eq!(
        aggregation.summary.excluded_revenue_by_cfop.get("5915"),
        Some(&brl(dec!(8000)))
    );
}

#[tokio::test]
async fn hybrid_base_setting_reaches_the_calculation() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    settings::change(
        &env.pool,
        company_scope(&company),
        "Ana",
        "own reading of the law",
        |s| s.hybrid_base = Some(HybridBase::ExcludingIcmsIss),
    )
    .await
    .expect("changes");

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");
    // Same value as crates/engine/tests/settings.rs.
    assert_eq!(
        outcome
            .comparison
            .result(SimplesRegime::Hybrid, Scenario::FinalConsumer),
        Some(brl(dec!(2755.20)))
    );
}

#[tokio::test]
async fn past_invoices_decide_a_coming_semester() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    load_test_rules(pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    let day = date(2089, 6, 15);
    insert(
        pool,
        company.id,
        &sale(day, dec!(100000), Some(("cnpj", CUSTOMER_CNPJ))),
    )
    .await;
    // R$ 60,000 of purchases with R$ 540 of test CBS: R$ 6,240 at the rates in force.
    insert(
        pool,
        company.id,
        &Doc {
            direction: "inbound",
            cbs: dec!(540),
            issuer: SUPPLIER_CNPJ,
            issuer_crt: Some(3),
            ..sale(day, dec!(60000), Some(("cnpj", COMPANY_CNPJ)))
        },
    )
    .await;
    let mut payload = RecalculationPayload {
        company_id: company.id,
        period_from: date(2089, 1, 1),
        period_to: date(2089, 12, 31),
        rules_on: None,
    };

    let error = comparison::run(pool, &payload)
        .await
        .expect_err("2089 only has test rates");
    assert!(error.to_string().contains("rules_on"), "{error}");

    payload.rules_on = Some(date(2090, 7, 1));
    let outcome = comparison::run(pool, &payload).await.expect("compares");
    let aggregation = &outcome.input.aggregation;
    assert_eq!(outcome.rules_version, TEST_RULES);
    assert_eq!(outcome.input.rules_on, date(2090, 7, 1));
    assert_eq!(aggregation.input.cbs_ibs_credits, brl(dec!(6240)));
    assert_eq!(aggregation.summary.converted_credits, brl(dec!(6240)));
    // The RBT12 is the last twelve months, which end with the period.
    assert_eq!(aggregation.input.rbt12, brl(dec!(100000)));
    // Twelve months of invoices: the gain is already yearly.
    assert_eq!(
        outcome.comparison.annual_gain,
        outcome.comparison.hybrid_gain()
    );

    payload.rules_on = Some(date(2088, 1, 1));
    comparison::run(pool, &payload)
        .await
        .expect_err("rules before the invoices");
}
