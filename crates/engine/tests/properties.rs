//! Engine invariants tested with random inputs (proptest).

mod common;

use common::{brl, fraction_pct, pct, reference_input, rules_2027};
use engine::{
    Annex, CreditBalance, Fraction, Money, RateReduction, ReducedSales, Settings, compare,
    effective_rate,
};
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

    /// With any reduction, credit and use of the credit balance, within the rates of the 2027
    /// annexes, the hybrid regime earns more above the break-even point and less below it.
    #[test]
    fn the_better_regime_changes_only_at_the_break_even_point(
        sales in (10_000i64..100_000_000).prop_map(|c| Decimal::new(c, 2)),
        effective_rate in 40i64..=213,
        cbs_ibs_share in 1385i64..=2500,
        essential in 0i64..=100,
        zero_rated in 0i64..=100,
        credit_percent in 0i64..=12,
        ignore in any::<bool>(),
        point in 0i64..=100,
    ) {
        let mut rules = rules_2027();
        rules.brackets[0].nominal_rate = pct(Decimal::new(effective_rate, 1));
        rules.brackets[0].apportionment.cbs = fraction_pct(Decimal::new(cbs_ibs_share, 2));
        let zero_rated = zero_rated.min(100 - essential);
        let settings = Settings {
            reduced_sales: ReducedSales::new([
                (RateReduction::EssentialItems, fraction_pct(essential.into())),
                (RateReduction::ZeroRated, fraction_pct(zero_rated.into())),
            ]).expect("up to 100%"),
            credit_balance: if ignore { CreditBalance::Ignore } else { CreditBalance::CountAsGain },
            ..Settings::default()
        };
        let share = Decimal::new(point, 2);
        let to_companies = (sales * share).round_dp(2);
        let mut input = reference_input(sales - to_companies, to_companies);
        input.cbs_ibs_credits = brl((sales * Decimal::new(credit_percent, 2)).round_dp(2));
        let c = compare(&input, &rules, &settings).expect("computes");

        let gain = c.hybrid_gain().value();
        let cent = Decimal::new(1, 2);
        match c.break_even {
            None => prop_assert!(gain <= cent, "never pays off, but gains {gain}"),
            Some(s) if c.b2b_share > s => prop_assert!(gain >= -cent, "{gain} above {s}"),
            Some(s) => prop_assert!(gain <= cent || c.b2b_share == s, "{gain} below {s}"),
        }
    }
}
