//! Reference case from the "Caso de referência" section of the Phase 1 requirements.
//! Every value must match to the cent.

mod common;

use common::{brl, reference_input, rules_2027};
use engine::{
    Annex, CalcError, Fraction, Scenario, Settings, SimplesRegime, compare, effective_rate,
};
use rust_decimal_macros::dec;

#[test]
fn results_by_regime_and_scenario() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");

    let pure_fc = c.results[0];
    assert_eq!(pure_fc.das, brl(dec!(400.00)));
    assert_eq!(pure_fc.credit_passed_on, brl(dec!(62.00)));
    assert_eq!(pure_fc.net_result, brl(dec!(2970.00)));

    let hybrid_fc = c.results[2];
    assert_eq!(hybrid_fc.scenario, Scenario::FinalConsumer);
    assert_eq!(hybrid_fc.base, brl(dec!(9049.77)));
    assert_eq!(hybrid_fc.das, brl(dec!(305.88)));
    assert_eq!(hybrid_fc.cbs_ibs_payable, brl(dec!(320.23)));
    assert_eq!(hybrid_fc.net_result, brl(dec!(2743.89)));

    let hybrid_b2b = c.results[3];
    assert_eq!(hybrid_b2b.scenario, Scenario::B2bStandardRegime);
    assert_eq!(hybrid_b2b.base, brl(dec!(9938.00)));
    assert_eq!(hybrid_b2b.credit_passed_on, brl(dec!(1043.49)));
    assert_eq!(hybrid_b2b.das, brl(dec!(335.90)));
    assert_eq!(hybrid_b2b.cbs_ibs_payable, brl(dec!(413.49)));
    assert_eq!(hybrid_b2b.net_result, brl(dec!(3602.10)));

    assert_eq!(
        c.result(SimplesRegime::Pure, Scenario::B2bStandardRegime),
        Some(brl(dec!(2970.00)))
    );
}

#[test]
fn break_even_is_26_35_percent() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");
    let break_even = c.break_even.expect("hybrid pays off at some point");
    assert_eq!(
        break_even.rounded(4),
        Fraction::new(dec!(0.2635)).expect("fraction")
    );
}

#[test]
fn only_final_consumers_recommends_pure() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");
    assert_eq!(c.b2b_share, Fraction::ZERO);
    assert_eq!(c.recommendation, SimplesRegime::Pure);
    assert_eq!(c.hybrid_result, brl(dec!(2743.89)));
}

#[test]
fn half_b2b_recommends_hybrid() {
    let c = compare(
        &reference_input(dec!(5000), dec!(5000)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");
    assert_eq!(c.b2b_share, Fraction::new(dec!(0.5)).expect("fraction"));
    assert_eq!(c.recommendation, SimplesRegime::Hybrid);
    // 0.5 × 3,602.10 + 0.5 × 2,743.89 = 3,172.995 → 3,173.00
    assert_eq!(c.hybrid_result, brl(dec!(3173.00)));
    assert_eq!(c.hybrid_gain(), brl(dec!(203.00)));
}

#[test]
fn trace_cites_the_rules() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");
    let hybrid_b2b_das = c
        .trace
        .iter()
        .find(|s| s.description == "Híbrido, B2B: DAS sem a fatia de CBS e IBS")
        .expect("step recorded");
    assert_eq!(hybrid_b2b_das.rule, "RN-07");
    assert_eq!(hybrid_b2b_das.formula, "R$ 9.938,00 × 4% × (1 − 15,5%)");
    assert_eq!(hybrid_b2b_das.value, brl(dec!(335.90)));
}

#[test]
fn effective_rate_of_bracket_two() {
    // (360,000 × 7.3% − 5,940) ÷ 360,000 = 5.65%
    let eff = effective_rate(&rules_2027(), Annex::I, brl(dec!(360000))).expect("computes");
    assert_eq!(eff.bracket, 2);
    assert_eq!(eff.rate.value(), dec!(0.0565));
}

#[test]
fn rejects_rbt12_above_brackets() {
    let r = effective_rate(&rules_2027(), Annex::I, brl(dec!(360000.01)));
    assert_eq!(r, Err(CalcError::Rbt12AboveBrackets(brl(dec!(360000.01)))));
}

#[test]
fn rejects_annex_without_rules() {
    let r = effective_rate(&rules_2027(), Annex::III, brl(dec!(1000)));
    assert_eq!(r, Err(CalcError::MissingRule { annex: Annex::III }));
}

#[test]
fn rejects_no_sales_and_negative_values() {
    let rules = rules_2027();
    assert_eq!(
        compare(
            &reference_input(dec!(0), dec!(0)),
            &rules,
            &Settings::default()
        ),
        Err(CalcError::NoSales)
    );
    let mut input = reference_input(dec!(10000), dec!(0));
    input.cbs_ibs_credits = brl(dec!(-1));
    assert_eq!(
        compare(&input, &rules, &Settings::default()),
        Err(CalcError::NegativeValue {
            field: "cbs_ibs_credits"
        })
    );
}

#[test]
fn comparison_serializes_decimals_as_strings() {
    let c = compare(
        &reference_input(dec!(10000), dec!(0)),
        &rules_2027(),
        &Settings::default(),
    )
    .expect("computes");
    let json = serde_json::to_value(&c).expect("serializes");
    assert_eq!(json["pure_result"], "2970.00");
    assert_eq!(json["recommendation"], "Pure");
}
