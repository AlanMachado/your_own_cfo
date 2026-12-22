//! Engine invariants tested with random inputs (proptest).

mod common;

use common::{brl, reference_input, rules_2027};
use engine::{Annex, Fraction, Money, Settings, compare, effective_rate};
use proptest::prelude::*;
use rust_decimal::Decimal;

/// Amounts in cents, from R$ 0.01 to R$ 10 million.
fn cents() -> impl Strategy<Value = Decimal> {
    (1i64..1_000_000_000).prop_map(|c| Decimal::new(c, 2))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2_000))]

    #[test]
    fn rounding_twice_equals_rounding_once(v in -1_000_000_000_000i64..1_000_000_000_000, scale in 0u32..6) {
        let m = Money::new(Decimal::new(v, scale));
        prop_assert_eq!(m.rounded().rounded(), m.rounded());
    }

    #[test]
    fn effective_rate_is_between_zero_and_nominal(rbt12 in 0i64..36_000_000) {
        let rules = rules_2027();
        let rbt12 = brl(Decimal::new(rbt12, 2));
        let eff = effective_rate(&rules, Annex::I, rbt12).expect("within brackets");
        let bracket = rules.bracket(Annex::I, rbt12).expect("bracket");
        prop_assert!(eff.rate.value() >= Decimal::ZERO);
        prop_assert!(eff.rate <= bracket.nominal_rate);
    }

    #[test]
    fn more_credit_never_hurts_the_hybrid(
        sales in cents(),
        extra in (1i64..=600_000).prop_map(|c| Decimal::new(c, 2)),
    ) {
        let rules = rules_2027();
        let mut input = reference_input(sales, Decimal::ZERO);
        let before = compare(&input, &rules, &Settings::default()).expect("computes");
        // Same amount paid, but a larger part of it becomes credit.
        input.cbs_ibs_credits = input.cbs_ibs_credits + brl(extra);
        input.purchases_with_credit = input.purchases_with_credit - brl(extra);
        prop_assume!(!input.purchases_with_credit.is_negative());
        let after = compare(&input, &rules, &Settings::default()).expect("computes");
        prop_assert!(after.results[2].net_result >= before.results[2].net_result);
        prop_assert!(after.results[3].net_result >= before.results[3].net_result);
    }

    #[test]
    fn regimes_tie_at_the_break_even_point(sales in cents()) {
        let rules = rules_2027();
        let c = compare(&reference_input(sales, Decimal::ZERO), &rules, &Settings::default()).expect("computes");
        // s* = 0 means "the hybrid always pays off": there is no tie point to check.
        if let Some(s) = c.break_even.filter(|s| *s > Fraction::ZERO) {
            let hybrid_fc = c.results[2].net_result;
            let hybrid_b2b = c.results[3].net_result;
            let mixed = hybrid_b2b * s + hybrid_fc * s.complement();
            let difference = (mixed - c.pure_result).value().abs();
            prop_assert!(difference <= Decimal::new(1, 2), "difference of {difference}");
        }
    }

    #[test]
    fn b2b_share_matches_sales(individuals in cents(), companies in cents()) {
        let c = compare(&reference_input(individuals, companies), &rules_2027(), &Settings::default()).expect("computes");
        let expected = Fraction::new(companies / (individuals + companies)).expect("fraction");
        prop_assert_eq!(c.b2b_share, expected);
    }
}
