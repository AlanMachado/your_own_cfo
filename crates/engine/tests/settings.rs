//! Effect of the accountant's settings on the comparison (RN-14 and RN-15), over the
//! reference case. Expected values were computed outside the engine.

mod common;

use std::num::NonZeroU32;

use common::{brl, reference_input, rules_2027};
use engine::{
    CalcError, HybridBase, PeriodLength, RecommendationReason, Settings, SimplesRegime, compare,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn excluding_icms_iss() -> Settings {
    Settings {
        hybrid_base: HybridBase::ExcludingIcmsIss,
        ..Settings::default()
    }
}

fn minimum_gain(value: Decimal) -> Settings {
    Settings {
        minimum_annual_gain: brl(value),
        ..Settings::default()
    }
}

#[test]
fn excluding_icms_lowers_the_hybrid_tax_on_consumers() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &excluding_icms_iss(),
    )
    .expect("computes");

    // ICMS is 34% of a 4% DAS, so CBS and IBS apply to 98.64% of the operation.
    let consumer = c.results[2];
    assert_eq!(consumer.base, brl(dec!(9061.48)));
    assert_eq!(consumer.das, brl(dec!(306.28)));
    assert_eq!(consumer.cbs_ibs_payable, brl(dec!(308.52)));
    assert_eq!(consumer.net_result, brl(dec!(2755.20)));

    // For companies the smaller tax is offset by the smaller credit: same result.
    let b2b = c.results[3];
    assert_eq!(b2b.credit_passed_on, brl(dec!(1029.30)));
    assert_eq!(b2b.cbs_ibs_payable, brl(dec!(399.30)));
    assert_eq!(b2b.net_result, brl(dec!(3602.10)));

    // The pure regime does not depend on the setting.
    assert_eq!(c.pure_result, brl(dec!(2970.00)));

    let base = c
        .trace
        .iter()
        .find(|s| s.description == "Híbrido, consumidor final: base mantendo o preço total")
        .expect("step recorded");
    assert_eq!(base.formula, "R$ 10.000,00 ÷ (1 + 10,5% × (1 − 4% × 34%))");
}

#[test]
fn excluding_icms_needs_the_share_in_the_rules() {
    let mut rules = rules_2027();
    rules.brackets[0].apportionment.icms_iss = None;
    let input = reference_input(dec!(10000), dec!(0));

    let error = compare(&input, &rules, &excluding_icms_iss()).expect_err("no share");
    assert_eq!(error.code(), "MISSING_ICMS_ISS_SHARE");
    assert!(matches!(
        error,
        CalcError::MissingIcmsIssShare { bracket: 1, .. }
    ));
    compare(&input, &rules, &Settings::default()).expect("the default does not need it");
}

#[test]
fn small_gain_does_not_justify_the_hybrid() {
    // Half the sales to companies: the hybrid earns R$ 203.00 more in one month.
    let input = reference_input(dec!(5000), dec!(5000));
    let rules = rules_2027();

    let c = compare(&input, &rules, &minimum_gain(dec!(2436.00))).expect("computes");
    assert_eq!(c.annual_gain, brl(dec!(2436.00)));
    assert_eq!(c.recommendation, SimplesRegime::Hybrid);
    assert_eq!(
        c.recommendation_reason,
        RecommendationReason::HybridEarnsMore
    );

    let c = compare(&input, &rules, &minimum_gain(dec!(2436.01))).expect("computes");
    assert_eq!(c.recommendation, SimplesRegime::Pure);
    assert_eq!(
        c.recommendation_reason,
        RecommendationReason::GainBelowMinimum
    );
}

#[test]
fn no_gain_recommends_pure_even_without_a_minimum() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");
    assert_eq!(c.annual_gain, brl(dec!(-2713.32)));
    assert_eq!(
        c.recommendation_reason,
        RecommendationReason::PureEarnsAtLeastAsMuch
    );
}

#[test]
fn annual_gain_depends_on_the_period_length() {
    let mut input = reference_input(dec!(5000), dec!(5000));
    let mut annual_gain = |period| {
        input.period = period;
        compare(&input, &rules_2027(), &Settings::default())
            .expect("computes")
            .annual_gain
    };
    let n = |v| NonZeroU32::new(v).expect("not zero");
    assert_eq!(annual_gain(PeriodLength::Months(n(12))), brl(dec!(203.00)));
    assert_eq!(annual_gain(PeriodLength::Months(n(6))), brl(dec!(406.00)));
    assert_eq!(annual_gain(PeriodLength::Days(n(73))), brl(dec!(1015.00)));
}
