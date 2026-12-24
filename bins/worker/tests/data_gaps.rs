//! What missing invoices and new companies do to a comparison (RN-02, RN-10), against a real
//! Postgres. The invoices are from 2089 and decide the first semester of 2090.

use chrono::NaiveDate;
use db::companies::{Company, set_activity_start, set_rbt12};
use engine::{Confidence, ConfidenceReason, PeriodLength, Rbt12Source, YearMonth};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use worker::tasks::comparison::{self, ComparisonOutcome, RecalculationPayload};

mod common;
use common::reference::*;
use common::{Env, env, new_company};

fn months(range: std::ops::RangeInclusive<u8>) -> Vec<YearMonth> {
    range
        .map(|m| YearMonth::new(2089, m).expect("month"))
        .collect()
}

/// A shop with one sale of `amount` to a consumer in each of these months of 2089.
async fn shop(env: &Env, sales: &[u32], amount: Decimal) -> Company {
    load_test_rules(&env.pool).await;
    let company = new_company(env, COMPANY_CNPJ).await;
    for month in sales {
        let doc = sale(date(2089, *month, 20), amount, None);
        insert(&env.pool, company.id, &doc).await;
    }
    company
}

async fn buy(env: &Env, company: &Company, day: NaiveDate) {
    let purchase = Doc {
        direction: "inbound",
        purpose: "normal",
        day,
        total: dec!(1000),
        cbs: dec!(0),
        simples_cbs: dec!(0),
        issuer: SUPPLIER_CNPJ,
        issuer_crt: Some(3),
        cfop: "5102",
        recipient: Some(("cnpj", COMPANY_CNPJ)),
    };
    insert(&env.pool, company.id, &purchase).await;
}

fn year_2089(company: &Company) -> RecalculationPayload {
    RecalculationPayload {
        company_id: company.id,
        period_from: date(2089, 1, 1),
        period_to: date(2089, 12, 31),
        rules_on: Some(date(2090, 1, 1)),
    }
}

async fn compare_2089(env: &Env, company: &Company) -> ComparisonOutcome {
    comparison::run(&env.pool, &year_2089(company))
        .await
        .expect("compares")
}

#[tokio::test]
async fn a_complete_year_has_high_confidence() {
    let Some(env) = env().await else { return };
    let every_month: Vec<u32> = (1..=12).collect();
    let company = shop(&env, &every_month, dec!(10000)).await;
    buy(&env, &company, date(2089, 6, 1)).await;

    let c = compare_2089(&env, &company).await.comparison;
    assert_eq!(c.confidence_reasons, []);
    assert_eq!(c.confidence, Confidence::High);
}

#[tokio::test]
async fn a_month_without_sales_lowers_the_confidence() {
    let Some(env) = env().await else { return };
    let but_may: Vec<u32> = (1..=12).filter(|m| *m != 5).collect();
    let company = shop(&env, &but_may, dec!(10000)).await;
    buy(&env, &company, date(2089, 5, 10)).await;

    // The RBT12 comes from the same invoices, so the rate is in doubt too.
    let computed = compare_2089(&env, &company).await;
    assert_eq!(
        computed.comparison.confidence_reasons,
        [
            ConfidenceReason::EmptyMonths,
            ConfidenceReason::IncompleteRbt12
        ]
    );
    assert_eq!(computed.comparison.confidence, Confidence::Low);
    let input = &computed.input.aggregation.input;
    assert_eq!(input.empty_months, months(5..=5));
    assert_eq!(input.rbt12_empty_months, months(5..=5));

    // With the RBT12 typed by the accountant, only the period is in doubt.
    set_rbt12(&env.pool, company.id, Some(dec!(110000)))
        .await
        .expect("rbt12");
    let entered = compare_2089(&env, &company).await.comparison;
    assert_eq!(entered.confidence_reasons, [ConfidenceReason::EmptyMonths]);
    assert_eq!(entered.confidence, Confidence::Medium);
}

#[tokio::test]
async fn a_shop_without_purchases_has_low_confidence() {
    let Some(env) = env().await else { return };
    let every_month: Vec<u32> = (1..=12).collect();
    let company = shop(&env, &every_month, dec!(10000)).await;

    let c = compare_2089(&env, &company).await.comparison;
    assert_eq!(c.confidence_reasons, [ConfidenceReason::MissingPurchases]);
    assert_eq!(c.confidence, Confidence::Low);
}

#[tokio::test]
async fn the_opening_day_makes_the_rbt12_proportional() {
    let Some(env) = env().await else { return };
    let company = shop(&env, &[10, 11, 12], dec!(20000)).await;
    buy(&env, &company, date(2089, 11, 5)).await;

    // Nobody said the company is new: nine months look like missing invoices.
    let unknown = compare_2089(&env, &company).await;
    assert_eq!(unknown.input.rbt12_source, Rbt12Source::Computed);
    assert_eq!(
        unknown.input.aggregation.input.rbt12,
        brl(dec!(60000)),
        "too low: the company sells R$ 20,000 a month"
    );
    assert_eq!(
        unknown.input.aggregation.input.rbt12_empty_months,
        months(1..=9)
    );
    assert_eq!(unknown.comparison.confidence, Confidence::Low);

    set_activity_start(&env.pool, company.id, Some(date(2089, 10, 10)))
        .await
        .expect("sets");
    let known = compare_2089(&env, &company).await;
    let input = &known.input.aggregation.input;
    assert_eq!(
        known.input.rbt12_source,
        Rbt12Source::Proportional {
            revenue: brl(dec!(60000)),
            period: PeriodLength::Months(3.try_into().expect("not zero")),
        }
    );
    // R$ 60,000 ÷ 3 × 12, in bracket 2 instead of 1.
    assert_eq!(input.rbt12, brl(dec!(240000)));
    assert_eq!(known.comparison.effective_rate.bracket, 2);
    // The period starts with the company, so the yearly gain is not diluted.
    assert_eq!(known.input.period_from, date(2089, 10, 10));
    assert_eq!(
        input.period,
        PeriodLength::Days(83.try_into().expect("not zero"))
    );
    assert_eq!(
        known.comparison.confidence_reasons,
        [ConfidenceReason::ShortPeriod]
    );
}

#[tokio::test]
async fn the_first_month_of_activity_uses_the_first_bracket() {
    let Some(env) = env().await else { return };
    load_test_rules(&env.pool).await;
    let company = new_company(&env, COMPANY_CNPJ).await;
    reference_month(&env.pool, company.id).await;
    set_activity_start(&env.pool, company.id, Some(date(2090, 1, 2)))
        .await
        .expect("sets");

    let outcome = comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");
    assert_eq!(outcome.input.rbt12_source, Rbt12Source::FirstBracket);
    assert_eq!(outcome.comparison.effective_rate.bracket, 1);
    assert_eq!(outcome.input.aggregation.input.rbt12_empty_months, []);
}

#[tokio::test]
async fn a_wrong_opening_day_is_refused() {
    let Some(env) = env().await else { return };
    let company = shop(&env, &[10, 11, 12], dec!(20000)).await;
    for (opened, expected) in [
        (date(2089, 10, 21), "has an invoice from 2089-10-20"),
        (date(2090, 1, 1), "after the period ends"),
    ] {
        set_activity_start(&env.pool, company.id, Some(opened))
            .await
            .expect("sets");
        let error = comparison::run(&env.pool, &year_2089(&company))
            .await
            .expect_err("refused");
        assert!(error.to_string().contains(expected), "{error}");
    }
}
