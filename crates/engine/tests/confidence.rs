//! Confidence of the recommendation (RN-10) over the reference case: R$ 10,000 of sales in a
//! month match the RBT12 of R$ 120,000 exactly.

mod common;

use std::num::NonZeroU32;

use common::{brl, reference_input, rules_2027};
use engine::{
    Annex, ComparisonInput, Confidence, ConfidenceReason, Fraction, PeriodLength, Rbt12Source,
    Settings, YearMonth, compare,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn months(n: u32) -> PeriodLength {
    PeriodLength::Months(NonZeroU32::new(n).expect("not zero"))
}

/// A full year of the reference case, half of it sold to companies.
fn full_year() -> ComparisonInput {
    ComparisonInput {
        period: months(12),
        purchases_with_credit: brl(dec!(72000)),
        cbs_ibs_credits: brl(dec!(7560)),
        ..reference_input(dec!(60000), dec!(60000))
    }
}

fn check(input: &ComparisonInput, level: Confidence, reasons: &[ConfidenceReason]) {
    let c = compare(input, &rules_2027(), &Settings::default()).expect("computes");
    assert_eq!(c.confidence_reasons, reasons, "{input:?}");
    assert_eq!(c.confidence, level, "{input:?}");
}

#[test]
fn a_full_year_of_classified_sales_is_high() {
    check(&full_year(), Confidence::High, &[]);
    let mut input = full_year();
    input.period = PeriodLength::Days(NonZeroU32::new(365).expect("not zero"));
    check(&input, Confidence::High, &[]);
}

#[test]
fn less_than_a_year_is_at_most_medium() {
    for period in [
        months(11),
        PeriodLength::Days(NonZeroU32::new(364).expect("not zero")),
    ] {
        let input = ComparisonInput {
            period,
            ..full_year()
        };
        check(&input, Confidence::Medium, &[ConfidenceReason::ShortPeriod]);
    }
}

#[test]
fn classification_limits() {
    use ConfidenceReason::{ManyUnclassifiedSales, SomeUnclassifiedSales};
    for (percent, level, reasons) in [
        (dec!(90.01), Confidence::High, vec![]),
        (dec!(90), Confidence::Medium, vec![SomeUnclassifiedSales]),
        (dec!(70), Confidence::Medium, vec![SomeUnclassifiedSales]),
        (dec!(69.99), Confidence::Low, vec![ManyUnclassifiedSales]),
    ] {
        let input = ComparisonInput {
            classified_fraction: Fraction::from_percent(percent).expect("fraction"),
            ..full_year()
        };
        check(&input, level, &reasons);
    }
}

#[test]
fn close_to_the_break_even_point_is_low() {
    // s* = 26.35%; 30% of the sales to companies is 3.65 points away.
    let input = ComparisonInput {
        sales_to_individuals: brl(dec!(84000)),
        sales_to_standard_regime: brl(dec!(36000)),
        ..full_year()
    };
    check(&input, Confidence::Low, &[ConfidenceReason::NearBreakEven]);
}

#[test]
fn sales_far_below_the_typed_rbt12_are_low() {
    // 70% of R$ 120,000 is R$ 84,000.
    let with_sales = |sales: Decimal| ComparisonInput {
        sales_to_individuals: brl(dec!(0)),
        sales_to_standard_regime: brl(sales),
        ..full_year()
    };
    check(&with_sales(dec!(84000)), Confidence::High, &[]);
    let missing = with_sales(dec!(83999.99));
    check(&missing, Confidence::Low, &[ConfidenceReason::MissingSales]);

    // A computed RBT12 comes from the same invoices and proves nothing.
    let computed = ComparisonInput {
        rbt12_source: Rbt12Source::Computed,
        ..missing.clone()
    };
    check(&computed, Confidence::High, &[]);

    // The accountant may accept less, or turn the check off.
    let settings = Settings {
        minimum_sales_coverage: Fraction::percent(50),
        ..Settings::default()
    };
    let c = compare(&missing, &rules_2027(), &settings).expect("computes");
    assert_eq!(c.confidence, Confidence::High);
}

#[test]
fn one_small_invoice_in_a_month_is_not_trusted() {
    // R$ 150 in January against a typed RBT12 of R$ 120,000: the case that was once "high".
    let input = ComparisonInput {
        period: months(1),
        purchases_with_credit: brl(dec!(0)),
        cbs_ibs_credits: brl(dec!(0)),
        ..reference_input(dec!(150), dec!(0))
    };
    let c = compare(&input, &rules_2027(), &Settings::default()).expect("computes");
    assert_eq!(c.confidence, Confidence::Low);
    assert_eq!(
        c.confidence_reasons,
        [
            ConfidenceReason::ShortPeriod,
            ConfidenceReason::MissingPurchases,
            ConfidenceReason::MissingSales
        ]
    );
    let steps: Vec<_> = c
        .trace
        .iter()
        .filter(|s| s.rule == "RN-10")
        .map(|s| (s.formula.as_str(), s.value))
        .collect();
    assert_eq!(
        steps,
        [
            ("R$ 150,00 × 12 ÷ 1", brl(dec!(1800.00))),
            ("R$ 120.000,00 × 70%", brl(dec!(84000.00))),
        ]
    );
}

#[test]
fn a_year_with_an_empty_month_is_at_most_medium() {
    let input = ComparisonInput {
        empty_months: vec![YearMonth::new(2027, 5).expect("month")],
        ..full_year()
    };
    check(&input, Confidence::Medium, &[ConfidenceReason::EmptyMonths]);
}

/// With the RBT12 also coming from those invoices, the rate itself may be wrong.
#[test]
fn an_rbt12_from_invoices_with_empty_months_is_low() {
    let input = ComparisonInput {
        rbt12_source: Rbt12Source::Computed,
        rbt12_empty_months: vec![YearMonth::new(2027, 5).expect("month")],
        ..full_year()
    };
    check(
        &input,
        Confidence::Low,
        &[ConfidenceReason::IncompleteRbt12],
    );
}

#[test]
fn a_shop_without_purchases_is_low_and_a_service_company_is_not() {
    let without_purchases = |annex| ComparisonInput {
        annex,
        purchases_with_credit: brl(dec!(0)),
        cbs_ibs_credits: brl(dec!(0)),
        ..full_year()
    };
    // Same rates under every annex, to change nothing but the kind of company.
    let mut rules = rules_2027();
    let shop = rules.brackets[0].clone();
    rules.brackets = [Annex::I, Annex::II, Annex::III]
        .into_iter()
        .map(|annex| engine::SimplesBracket {
            annex,
            ..shop.clone()
        })
        .collect();
    for (annex, missing) in [(Annex::I, true), (Annex::II, true), (Annex::III, false)] {
        let c = compare(&without_purchases(annex), &rules, &Settings::default()).expect("computes");
        assert_eq!(
            c.confidence_reasons
                .contains(&ConfidenceReason::MissingPurchases),
            missing,
            "{annex:?}"
        );
    }
}

/// Start of activity (RN-02): the proportional RBT12 sets the bracket and is explained.
#[test]
fn proportional_rbt12_is_shown_in_the_trace() {
    // R$ 45,000 in 3 months: R$ 180,000 a year.
    let revenue = brl(dec!(45000));
    let input = ComparisonInput {
        rbt12: months(3).annualize(revenue),
        rbt12_source: Rbt12Source::Proportional {
            revenue,
            period: months(3),
        },
        period: months(3),
        ..full_year()
    };
    let c = compare(&input, &rules_2027(), &Settings::default()).expect("computes");
    assert_eq!(c.trace[0].rule, "RN-02");
    assert_eq!(c.trace[0].formula, "R$ 45.000,00 × 12 ÷ 3");
    assert_eq!(c.trace[0].value, brl(dec!(180000)));
    // It comes from the invoices, so it says nothing about missing ones.
    assert_eq!(c.confidence_reasons, [ConfidenceReason::ShortPeriod]);
}

#[test]
fn first_two_months_of_activity_use_the_first_bracket() {
    let input = ComparisonInput {
        rbt12: brl(dec!(0)),
        rbt12_source: Rbt12Source::FirstBracket,
        period: months(1),
        ..reference_input(dec!(5000), dec!(5000))
    };
    let c = compare(&input, &rules_2027(), &Settings::default()).expect("computes");
    assert_eq!(c.effective_rate.bracket, 1);
    assert_eq!(c.pure_result, brl(dec!(2970.00)));
}
