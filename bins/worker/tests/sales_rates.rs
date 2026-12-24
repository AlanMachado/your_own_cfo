//! Reduced rates, credit balance and exports from the stored invoices and settings to the stored
//! result, against a real Postgres. Amounts are explained in crates/engine/tests/sales_rates.rs.

use db::companies::{Company, set_rbt12};
use engine::{
    CalcError, ComparisonWarning, CreditBalance, Fraction, RateReduction, ReducedSales, Scenario,
    SettingSource, SimplesRegime,
};
use rust_decimal_macros::dec;
use worker::settings::{self, company_scope, office_scope};
use worker::tasks::comparison::{self, ComparisonOutcome};

mod common;
use common::reference::*;
use common::{Env, env};

fn all_sales(reduction: RateReduction) -> Option<ReducedSales> {
    Some(ReducedSales::new([(reduction, Fraction::ONE)]).expect("100%"))
}

async fn compare_january(env: &Env, company: &Company) -> ComparisonOutcome {
    comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares")
}

#[tokio::test]
async fn marked_sales_pay_the_reduced_rate() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let before = compare_january(&env, &company).await;

    settings::change(
        &env.pool,
        company_scope(&company),
        "Ana",
        "sells only medicines",
        |s| s.reduced_sales = all_sales(RateReduction::EssentialItems),
    )
    .await
    .expect("changes");
    let after = compare_january(&env, &company).await;

    let to_consumers = |o: &ComparisonOutcome| {
        o.comparison
            .result(SimplesRegime::Hybrid, Scenario::FinalConsumer)
    };
    assert_eq!(to_consumers(&before), Some(brl(dec!(2743.89))));
    assert_eq!(to_consumers(&after), Some(brl(dec!(3272.55))));
    assert_eq!(after.comparison.sales_rates[0].rate.value(), dec!(0.042));
    assert_eq!(
        after.input.settings.sources.reduced_sales,
        SettingSource::Company
    );
    assert_eq!(after.comparison.sensitivity.len(), 2);
}

#[tokio::test]
async fn shares_above_all_the_sales_are_not_saved() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let too_much = serde_json::from_value(serde_json::json!({
        "essential_items": "0.8", "zero_rated": "0.3"
    }))
    .expect("parses");
    let error = settings::change(
        &env.pool,
        company_scope(&company),
        "Ana",
        "typing mistake",
        |s| s.reduced_sales = Some(too_much),
    )
    .await
    .expect_err("110%");
    let code = error.downcast_ref::<CalcError>().map(CalcError::code);
    assert_eq!(code, Some("INVALID_SETTING"));
}

#[tokio::test]
async fn the_office_decides_what_a_credit_balance_is_worth() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let scope = office_scope(&company);
    settings::change(&env.pool, scope, "Ana", "food basket only", |s| {
        s.reduced_sales = all_sales(RateReduction::ZeroRated);
    })
    .await
    .expect("changes");
    let counted = compare_january(&env, &company).await.comparison;
    settings::change(&env.pool, scope, "Ana", "refunds take long", |s| {
        s.credit_balance = Some(CreditBalance::Ignore);
    })
    .await
    .expect("changes");
    let ignored = compare_january(&env, &company).await.comparison;

    for c in [&counted, &ignored] {
        assert_eq!(c.credit_balance, brl(dec!(630)));
        assert_eq!(c.warnings, [ComparisonWarning::CreditBalance]);
    }
    assert_eq!(
        counted.hybrid_result - ignored.hybrid_result,
        brl(dec!(630))
    );
}

#[tokio::test]
async fn exports_stay_out_of_the_comparison_and_of_the_rbt12() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let without = compare_january(&env, &company).await;

    let abroad = |day| Doc {
        cfop: "7102",
        ..sale(day, dec!(40000), None)
    };
    insert(&env.pool, company.id, &abroad(date(2090, 1, 20))).await;
    let with = compare_january(&env, &company).await;
    assert_eq!(with.input.aggregation.input.export_sales, brl(dec!(40000)));
    assert_eq!(with.input.aggregation.summary.export_sales_count, 1);
    assert_eq!(with.comparison.warnings, [ComparisonWarning::ExportSales]);
    assert_eq!(
        with.comparison.hybrid_result,
        without.comparison.hybrid_result
    );
    assert_eq!(with.comparison.b2b_share, without.comparison.b2b_share);

    // Domestic and foreign revenue have separate RBT12s.
    set_rbt12(&env.pool, company.id, None)
        .await
        .expect("clears");
    let day = date(2089, 6, 10);
    insert(&env.pool, company.id, &abroad(day)).await;
    insert(&env.pool, company.id, &sale(day, dec!(5000), None)).await;
    let computed = compare_january(&env, &company).await;
    assert_eq!(computed.input.aggregation.input.rbt12, brl(dec!(5000)));
    assert_eq!(computed.input.rbt12_invoices, Some(1));
}
