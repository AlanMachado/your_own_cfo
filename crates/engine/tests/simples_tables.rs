//! Effective rate with an ISS cap and a revenue sublimit (RN-02), and the checks on rule sets.

mod common;

use common::{brl, fraction_pct, pct, reference_input, rules_2027};
use engine::{
    Annex, Apportionment, CalcError, ComparisonInput, ComparisonWarning, Fraction, HybridBase,
    IssCap, Rules, Settings, SimplesBracket, compare, effective_rate,
};
use rust_decimal_macros::dec;

/// Annex III, bracket 5, numbered 1 because it is alone here.
fn annex_iii() -> SimplesBracket {
    SimplesBracket {
        annex: Annex::III,
        number: 1,
        rbt12_limit: brl(dec!(4800000)),
        nominal_rate: pct(dec!(21)),
        deduction: brl(dec!(125640)),
        apportionment: Apportionment {
            cbs: fraction_pct(dec!(15.43)),
            ibs: fraction_pct(dec!(0.17)),
            icms_iss: Some(fraction_pct(dec!(33.5))),
        },
        iss_cap: Some(IssCap {
            above: pct(dec!(14.92537)),
            iss_rate: pct(dec!(5)),
            cbs: fraction_pct(dec!(23.20)),
            ibs: fraction_pct(dec!(0.26)),
        }),
    }
}

fn rules() -> Rules {
    Rules {
        revenue_sublimit: Some(brl(dec!(3600000))),
        brackets: vec![annex_iii()],
        ..rules_2027()
    }
}

/// Sales of R$ 100,000 to consumers, over an RBT12 of R$ 3,000,000: effective rate of 16.812%.
fn capped_input() -> ComparisonInput {
    ComparisonInput {
        annex: Annex::III,
        rbt12: brl(dec!(3000000)),
        ..reference_input(dec!(100000), dec!(0))
    }
}

#[test]
fn below_the_cap_the_usual_shares_apply() {
    // 21% − 125,640 ÷ 2,000,000 = 14.718%, under the 14.92537% of the cap.
    let eff = effective_rate(&rules(), Annex::III, brl(dec!(2000000))).expect("computes");
    assert_eq!(eff.rate, pct(dec!(14.718)));
    assert!(!eff.iss_capped);
    assert_eq!(eff.apportionment, annex_iii().apportionment);
}

#[test]
fn above_the_cap_iss_stops_at_5_percent_of_revenue() {
    let eff = effective_rate(&rules(), Annex::III, brl(dec!(3000000))).expect("computes");
    assert_eq!(eff.rate, pct(dec!(16.812)));
    assert!(eff.iss_capped);

    // Over R$ 100,000: CBS = 100,000 × (16.812% − 5%) × 23.20%, IBS with 0.26%, ISS = 5%.
    let das = brl(dec!(100000)) * eff.rate;
    let share = eff.apportionment;
    assert_eq!((das * share.cbs).rounded(), brl(dec!(2740.38)));
    assert_eq!((das * share.ibs).rounded(), brl(dec!(30.71)));
    let iss = share.icms_iss.expect("ISS share");
    assert_eq!((das * iss).rounded(), brl(dec!(5000.00)));
}

#[test]
fn comparison_uses_and_explains_the_cap() {
    let c = compare(&capped_input(), &rules(), &Settings::default()).expect("computes");
    assert!(c.effective_rate.iss_capped);
    assert_eq!(c.results[0].das, brl(dec!(16812.00)));
    assert_eq!(c.results[0].credit_passed_on, brl(dec!(2771.09)));

    let steps: Vec<_> = c
        .trace
        .iter()
        .filter(|s| s.rule == "RN-02")
        .map(|s| (s.formula.as_str(), s.value))
        .collect();
    assert_eq!(
        steps,
        [
            (
                "R$ 3.000.000,00 × 21% − R$ 125.640,00",
                brl(dec!(504360.00))
            ),
            (
                "R$ 3.000.000,00 × (16,812% − 5%) × (23,2% + 0,26%)",
                brl(dec!(83132.86))
            ),
        ]
    );
}

#[test]
fn hybrid_base_without_iss_takes_out_the_capped_iss() {
    let settings = Settings {
        hybrid_base: HybridBase::ExcludingIcmsIss,
        ..Settings::default()
    };
    let c = compare(&capped_input(), &rules(), &settings).expect("computes");
    // 100,000 ÷ (1 + 10.5% × (1 − 5%)).
    assert_eq!(c.results[2].base, brl(dec!(90929.76)));
}

#[test]
fn rbt12_above_the_sublimit_is_refused() {
    let limit = brl(dec!(3600000));
    effective_rate(&rules(), Annex::III, limit).expect("the sublimit itself is inside");
    let error = effective_rate(&rules(), Annex::III, brl(dec!(3600000.01))).expect_err("above");
    assert_eq!(error.code(), "RBT12_ABOVE_SUBLIMIT");
    assert!(error.needs_manual_review());
}

/// The accountant's answer: warn from R$ 3 million on, and leave the numbers alone.
#[test]
fn warns_near_the_sublimit_from_the_amount_the_accountant_chose() {
    let at = |rbt12, settings: &Settings, rules: &Rules| {
        let input = ComparisonInput {
            rbt12: brl(rbt12),
            ..capped_input()
        };
        compare(&input, rules, settings).expect("computes")
    };
    let default = Settings::default();
    assert_eq!(at(dec!(2999999.99), &default, &rules()).warnings, []);
    let near = at(dec!(3000000), &default, &rules());
    assert_eq!(near.warnings, [ComparisonWarning::NearSublimit]);

    let later = Settings {
        sublimit_alert_from: brl(dec!(3400000)),
        ..Settings::default()
    };
    let quiet = at(dec!(3000000), &later, &rules());
    assert_eq!(quiet.warnings, []);
    assert_eq!(quiet.confidence, near.confidence);
    assert_eq!(quiet.hybrid_result, near.hybrid_result);

    // Rules without a sublimit have nothing to be near of.
    let without_sublimit = Rules {
        revenue_sublimit: None,
        ..rules()
    };
    assert_eq!(at(dec!(3000000), &default, &without_sublimit).warnings, []);
}

#[test]
fn check_finds_typing_mistakes() {
    let with = |change: fn(&mut SimplesBracket)| {
        let mut bracket = annex_iii();
        change(&mut bracket);
        Rules {
            brackets: vec![bracket],
            ..rules()
        }
    };
    rules().check().expect("valid");
    rules_2027().check().expect("valid");

    for broken in [
        with(|b| b.number = 2),
        with(|b| b.rbt12_limit = brl(dec!(0))),
        with(|b| b.apportionment.cbs = fraction_pct(dec!(66.4))),
        with(|b| b.annex = Annex::I),
        with(|b| b.iss_cap.as_mut().expect("cap").above = pct(dec!(4.9))),
        with(|b| b.iss_cap.as_mut().expect("cap").cbs = Fraction::ONE),
        Rules {
            brackets: vec![annex_iii(), annex_iii()],
            ..rules()
        },
    ] {
        let error = broken.check().expect_err("invalid");
        assert!(matches!(error, CalcError::InvalidRules { .. }), "{error}");
    }
}
