#![allow(dead_code)]

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use engine::{
    Annex, Apportionment, ComparisonInput, Fraction, Money, PeriodLength, RateReduction,
    Rbt12Source, Rules, SimplesBracket, TaxRate,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

pub fn brl(v: Decimal) -> Money {
    Money::new(v)
}

pub fn pct(v: Decimal) -> TaxRate {
    TaxRate::from_percent(v).expect("valid test rate")
}

pub fn fraction_pct(v: Decimal) -> Fraction {
    Fraction::from_percent(v).expect("valid test fraction")
}

/// 2027 rules used in tests.
///
/// - Annex I, bracket 1: CBS and IBS apportionment from the 2027 table (15.33% and 0.17%).
/// - Annex I, bracket 2: real nominal rate and deduction; the apportionment is FICTITIOUS,
///   used only by the effective-rate tests. Do not use it as legal data.
pub fn rules_2027() -> Rules {
    Rules {
        version: "test-2027".into(),
        effective_from: "2027-01-01".into(),
        cbs_rate: pct(dec!(10.4)),
        ibs_rate: pct(dec!(0.1)),
        revenue_sublimit: None,
        rate_reductions: BTreeMap::from([
            (RateReduction::RegulatedProfessions, fraction_pct(dec!(30))),
            (RateReduction::EssentialItems, fraction_pct(dec!(60))),
            (RateReduction::ZeroRated, Fraction::ONE),
        ]),
        brackets: vec![
            SimplesBracket {
                annex: Annex::I,
                number: 1,
                rbt12_limit: brl(dec!(180000)),
                nominal_rate: pct(dec!(4)),
                deduction: brl(dec!(0)),
                apportionment: Apportionment {
                    cbs: fraction_pct(dec!(15.33)),
                    ibs: fraction_pct(dec!(0.17)),
                    icms_iss: Some(fraction_pct(dec!(34))),
                },
                iss_cap: None,
            },
            SimplesBracket {
                annex: Annex::I,
                number: 2,
                rbt12_limit: brl(dec!(360000)),
                nominal_rate: pct(dec!(7.3)),
                deduction: brl(dec!(5940)),
                apportionment: Apportionment {
                    cbs: fraction_pct(dec!(15.33)),
                    ibs: fraction_pct(dec!(0.17)),
                    icms_iss: Some(fraction_pct(dec!(34))),
                },
                iss_cap: None,
            },
        ],
    }
}

/// Reference case from the requirements document: retail, Annex I, bracket 1,
/// R$ 10,000 in sales and R$ 6,000 in purchases with R$ 630 of CBS and IBS shown.
pub fn reference_input(to_individuals: Decimal, to_standard_regime: Decimal) -> ComparisonInput {
    ComparisonInput {
        period: PeriodLength::Months(NonZeroU32::MIN),
        empty_months: Vec::new(),
        annex: Annex::I,
        rbt12: brl(dec!(120000)),
        rbt12_source: Rbt12Source::Entered,
        rbt12_empty_months: Vec::new(),
        sales_to_individuals: brl(to_individuals),
        sales_to_standard_regime: brl(to_standard_regime),
        sales_to_simples: brl(dec!(0)),
        export_sales: Money::ZERO,
        purchases_with_credit: brl(dec!(6000)),
        cbs_ibs_credits: brl(dec!(630)),
        purchases_without_credit: brl(dec!(0)),
        classified_fraction: Fraction::ONE,
    }
}
