//! Reduced rates, credit balance, exports and sensitivity over the reference case. Expected
//! values were computed outside the engine.

mod common;

use common::{brl, fraction_pct, reference_input, rules_2027};
use engine::{
    CalcError, Comparison, ComparisonInput, ComparisonWarning, CreditBalance, Fraction, HybridBase,
    RateReduction, ReducedSales, Settings, SettingsOverride, SimplesRegime, compare,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;

fn reduced(shares: &[(RateReduction, Decimal)]) -> Settings {
    let shares = shares.iter().map(|(r, share)| (*r, fraction_pct(*share)));
    Settings {
        reduced_sales: ReducedSales::new(shares).expect("up to 100%"),
        ..Settings::default()
    }
}

fn ignoring_balance(settings: Settings) -> Settings {
    Settings {
        credit_balance: CreditBalance::Ignore,
        ..settings
    }
}

fn run(input: &ComparisonInput, settings: &Settings) -> Comparison {
    compare(input, &rules_2027(), settings).expect("computes")
}

fn formula<'a>(c: &'a Comparison, description: &str) -> &'a str {
    let step = c.trace.iter().find(|s| s.description == description);
    &step.expect("step recorded").formula
}

/// Goods bought and sold with 60% less CBS and IBS: the purchases bring R$ 252 instead of R$ 630.
fn essential_goods() -> ComparisonInput {
    ComparisonInput {
        cbs_ibs_credits: brl(dec!(252)),
        ..reference_input(dec!(6000), dec!(4000))
    }
}

#[test]
fn a_reduced_rate_can_change_the_recommendation() {
    let unmarked = run(&essential_goods(), &Settings::default());
    assert_eq!(unmarked.hybrid_result, brl(dec!(3087.17)));
    assert_eq!(unmarked.recommendation, SimplesRegime::Pure);
    let s = unmarked.break_even.expect("break-even");
    assert_eq!(s.rounded(4), fraction_pct(dec!(70.39)));

    let c = run(
        &essential_goods(),
        &reduced(&[(RateReduction::EssentialItems, dec!(100))]),
    );
    let consumer = c.results[2];
    assert_eq!(consumer.base, brl(dec!(9596.93)));
    assert_eq!(consumer.das, brl(dec!(324.38)));
    assert_eq!(consumer.cbs_ibs_payable, brl(dec!(151.07)));
    assert_eq!(consumer.net_result, brl(dec!(3272.55)));
    // A company takes less credit, but the hybrid also owes less: same result.
    let b2b = c.results[3];
    assert_eq!(b2b.credit_passed_on, brl(dec!(417.40)));
    assert_eq!(b2b.net_result, brl(dec!(3602.10)));

    // The DAS charges the annex rate on every sale, so the pure regime does not change.
    assert_eq!(c.pure_result, unmarked.pure_result);
    assert_eq!(c.hybrid_result, brl(dec!(3404.37)));
    assert_eq!(c.annual_gain, brl(dec!(676.44)));
    assert_eq!(c.recommendation, SimplesRegime::Hybrid);
    let s = c.break_even.expect("break-even");
    assert_eq!(s.rounded(4), fraction_pct(dec!(22.89)));
}

#[test]
fn each_part_of_the_sales_has_its_own_rate() {
    let c = run(
        &reference_input(dec!(5000), dec!(5000)),
        &reduced(&[
            (RateReduction::ZeroRated, dec!(10)),
            (RateReduction::EssentialItems, dec!(40)),
        ]),
    );
    let rates: Vec<_> = c
        .sales_rates
        .iter()
        .map(|p| (p.reduction, p.share.value(), p.rate.value()))
        .collect();
    assert_eq!(
        rates,
        [
            (None, dec!(0.5), dec!(0.105)),
            (Some(RateReduction::EssentialItems), dec!(0.4), dec!(0.0420)),
            (Some(RateReduction::ZeroRated), dec!(0.1), dec!(0)),
        ]
    );
    assert_eq!(c.results[2].base, brl(dec!(9363.66)));
    assert_eq!(c.results[2].net_result, brl(dec!(3047.17)));
    assert_eq!(c.results[3].credit_passed_on, brl(dec!(688.70)));
    assert_eq!(c.hybrid_result, brl(dec!(3324.64)));

    assert_eq!(
        formula(&c, "Híbrido, consumidor final: base mantendo o preço total"),
        "R$ 10.000,00 × 50% ÷ (1 + 10,5%) + R$ 10.000,00 × 40% ÷ (1 + 4,2%) \
         + R$ 10.000,00 × 10% ÷ (1 + 0%)"
    );
    assert_eq!(
        formula(
            &c,
            "Híbrido, B2B: CBS e IBS destacados (crédito do cliente)"
        ),
        "R$ 9.938,00 × (50% × 10,5% + 40% × 4,2% + 10% × 0%)"
    );
}

#[test]
fn regulated_professions_pay_thirty_percent_less() {
    let c = run(
        &reference_input(dec!(5000), dec!(5000)),
        &reduced(&[(RateReduction::RegulatedProfessions, dec!(100))]),
    );
    assert_eq!(c.results[2].base, brl(dec!(9315.32)));
    assert_eq!(c.hybrid_result, brl(dec!(3301.28)));
}

#[test]
fn a_reduction_adds_to_the_icms_outside_the_base() {
    let c = run(
        &reference_input(dec!(10000), dec!(0)),
        &Settings {
            hybrid_base: HybridBase::ExcludingIcmsIss,
            ..reduced(&[(RateReduction::EssentialItems, dec!(100))])
        },
    );
    assert_eq!(
        formula(&c, "Híbrido, consumidor final: base mantendo o preço total"),
        "R$ 10.000,00 ÷ (1 + 4,2% × (1 − 4% × 34%))"
    );
    // 10,000 ÷ (1 + 0.042 × 0.9864)
    assert_eq!(c.results[2].base, brl(dec!(9602.19)));
}

#[test]
fn a_reduction_must_be_in_the_rules() {
    let mut rules = rules_2027();
    rules.rate_reductions.clear();
    let input = reference_input(dec!(10000), dec!(0));
    let marked = reduced(&[(RateReduction::ZeroRated, dec!(5))]);

    let error = compare(&input, &rules, &marked).expect_err("the rules do not have it");
    assert_eq!(error.code(), "MISSING_RATE_REDUCTION");
    assert!(error.to_string().contains("zero_rated"), "{error}");
    compare(&input, &rules, &Settings::default()).expect("not needed without reduced sales");
}

#[test]
fn reduced_sales_never_pass_all_the_sales() {
    let half = |r| (r, fraction_pct(dec!(50)));
    let whole = [RateReduction::EssentialItems, RateReduction::ZeroRated].map(half);
    let all = ReducedSales::new(whole).expect("exactly 100%");
    assert_eq!(all.full_rate_share(), Ok(Fraction::ZERO));

    let too_much = RateReduction::ALL.map(half);
    let error = ReducedSales::new(too_much).expect_err("150%");
    assert_eq!(error.code(), "INVALID_SETTING");
    let twice = [RateReduction::ZeroRated; 2].map(half);
    ReducedSales::new(twice).expect_err("the same reduction twice");

    // Stored settings skip the constructor, so they are checked too.
    let stored: SettingsOverride = serde_json::from_str(
        r#"{"reduced_sales": {"essential_items": "0.7", "zero_rated": "0.4"}}"#,
    )
    .expect("parses");
    assert!(matches!(
        stored.validate(),
        Err(CalcError::InvalidSetting {
            field: "reduced_sales",
            ..
        })
    ));
}

/// Credits of R$ 1,000: more than the tax on sales to consumers, less than on sales to companies.
fn large_credits(to_individuals: Decimal, to_companies: Decimal) -> ComparisonInput {
    ComparisonInput {
        cbs_ibs_credits: brl(dec!(1000)),
        ..reference_input(to_individuals, to_companies)
    }
}

#[test]
fn a_credit_balance_is_a_gain_unless_ignored() {
    let input = large_credits(dec!(5000), dec!(5000));
    let counted = run(&input, &Settings::default());
    assert_eq!(counted.credit_balance, brl(dec!(3.14)));
    assert_eq!(counted.warnings, [ComparisonWarning::CreditBalance]);
    assert_eq!(counted.hybrid_result, brl(dec!(3173.00)));

    let ignored = run(&input, &ignoring_balance(Settings::default()));
    assert_eq!(ignored.credit_balance, brl(dec!(3.14)));
    assert_eq!(ignored.warnings, [ComparisonWarning::CreditBalance]);
    // Only the balance of all the sales together is lost, not the R$ 49.77 that the sales to
    // consumers alone would leave: the rest pays the tax on the sales to companies.
    assert_eq!(ignored.hybrid_result, brl(dec!(3169.86)));
    assert_eq!(ignored.results[2].net_result, brl(dec!(2694.12)));
    assert_eq!(ignored.results[2].cbs_ibs_payable, brl(dec!(-49.77)));
    assert_eq!(ignored.results[3].net_result, brl(dec!(3602.10)));
    assert_eq!(
        formula(&ignored, "Resultado do híbrido com a fatia B2B real"),
        "50% × R$ 3.645,59 + 50% × R$ 2.694,12 − R$ 0,00"
    );
}

#[test]
fn ignoring_changes_nothing_without_a_balance() {
    let input = large_credits(dec!(1000), dec!(9000));
    let ignored = run(&input, &ignoring_balance(Settings::default()));
    assert_eq!(ignored.credit_balance, brl(dec!(0)));
    assert!(ignored.warnings.is_empty());
    assert_eq!(ignored.hybrid_result, brl(dec!(3516.28)));
    assert_eq!(
        ignored.hybrid_result,
        run(&input, &Settings::default()).hybrid_result
    );
}

#[test]
fn zero_rated_sales_leave_every_credit_as_balance() {
    let input = reference_input(dec!(10000), dec!(0));
    let zero_rated = reduced(&[(RateReduction::ZeroRated, dec!(100))]);
    let counted = run(&input, &zero_rated);
    assert_eq!(counted.credit_balance, brl(dec!(630)));
    assert_eq!(counted.annual_gain, brl(dec!(8304.00)));
    let ignored = run(&input, &ignoring_balance(zero_rated));
    assert_eq!(ignored.annual_gain, brl(dec!(744.00)));
    assert_eq!(ignored.break_even, Some(Fraction::ZERO));
}

#[test]
fn exports_only_add_a_warning() {
    let input = reference_input(dec!(5000), dec!(5000));
    let exporting = ComparisonInput {
        export_sales: brl(dec!(7000)),
        ..input.clone()
    };
    let without = run(&input, &Settings::default());
    let with = run(&exporting, &Settings::default());
    assert_eq!(with.warnings, [ComparisonWarning::ExportSales]);
    assert_eq!(with.hybrid_result, without.hybrid_result);
    assert_eq!(with.b2b_share, without.b2b_share);
}

#[test]
fn sensitivity_shows_ten_points_to_each_side() {
    let points = |individuals, companies, settings: &Settings| -> Vec<_> {
        run(&reference_input(individuals, companies), settings)
            .sensitivity
            .into_iter()
            .map(|p| (p.b2b_share.value(), p.annual_gain, p.recommendation))
            .collect()
    };
    let default = Settings::default();
    assert_eq!(
        points(dec!(5000), dec!(5000), &default),
        [
            (dec!(0.4), brl(dec!(1406.04)), SimplesRegime::Hybrid),
            (dec!(0.6), brl(dec!(3465.84)), SimplesRegime::Hybrid),
        ]
    );
    // The accountant's minimum gain counts here too.
    let minimum = Settings {
        minimum_annual_gain: brl(dec!(2000)),
        ..Settings::default()
    };
    assert_eq!(
        points(dec!(5000), dec!(5000), &minimum)[0].2,
        SimplesRegime::Pure
    );
    // Nothing below 0% or above 100%.
    assert_eq!(
        points(dec!(10000), dec!(0), &default),
        [(dec!(0.1), brl(dec!(-1683.48)), SimplesRegime::Pure)]
    );
    let near_the_end = points(dec!(500), dec!(9500), &default);
    assert_eq!(near_the_end[0].0, dec!(0.85));
    assert_eq!(near_the_end[1].0, dec!(1));
}
