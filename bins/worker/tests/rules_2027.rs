//! The 2027 rules file (`rules/2027.1.json`) against properties the published tables have.

use db::rules::RuleSet;
use engine::{
    Annex, Fraction, Money, RateReduction, Rules, SimplesBracket, TaxRate, effective_rate,
};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use worker::tasks::comparison::to_engine_rules;

const ANNEXES: [Annex; 5] = [Annex::I, Annex::II, Annex::III, Annex::IV, Annex::V];

fn rule_set() -> RuleSet {
    serde_json::from_str(include_str!("../../../rules/2027.1.json")).expect("parses")
}

fn rules() -> Rules {
    let rules = to_engine_rules(&rule_set()).expect("valid rules");
    rules.check().expect("consistent rules");
    rules
}

fn of(rules: &Rules, annex: Annex) -> Vec<&SimplesBracket> {
    rules.brackets.iter().filter(|b| b.annex == annex).collect()
}

/// The effective rate a bracket gives at some RBT12, before any cap.
fn rate_at(b: &SimplesBracket, rbt12: Decimal) -> Decimal {
    (rbt12 * b.nominal_rate.value() - b.deduction.value()) / rbt12
}

#[test]
fn five_annexes_with_six_brackets_not_validated_by_the_file() {
    let set = rule_set();
    assert!(!set.validated && set.validated_by.is_none());
    let rules = rules();
    assert_eq!(rules.total_rate().expect("rate").value(), dec!(0.105));
    for annex in ANNEXES {
        let limits: Vec<_> = of(&rules, annex)
            .iter()
            .map(|b| b.rbt12_limit.value())
            .collect();
        assert_eq!(
            limits,
            [
                dec!(180000),
                dec!(360000),
                dec!(720000),
                dec!(1800000),
                dec!(3600000),
                dec!(4800000)
            ]
        );
    }
}

/// CBS and IBS together: 10.5% less 30%, less 60% and nothing.
#[test]
fn every_reduction_has_its_rate() {
    let rules = rules();
    let rates = RateReduction::ALL.map(|r| rules.reduced_rate(r).expect("in the file").value());
    assert_eq!(rates, [dec!(0.0735), dec!(0.042), dec!(0)]);
}

/// A wrong nominal rate or deduction would make the tax jump between two brackets.
#[test]
fn effective_rate_does_not_jump_between_brackets() {
    let rules = rules();
    for annex in ANNEXES {
        // The 6th bracket jumps by law: it has no ICMS, ISS or IBS.
        for pair in of(&rules, annex)[..5].windows(2) {
            let limit = pair[0].rbt12_limit.value();
            assert_eq!(
                rate_at(pair[0], limit),
                rate_at(pair[1], limit),
                "annex {annex:?}, bracket {}",
                pair[0].number
            );
        }
    }
}

/// CBS and IBS replaced PIS and Cofins, always in the same proportion: about 90 to 1.
#[test]
fn cbs_and_ibs_shares_keep_their_proportion() {
    let rules = rules();
    for b in rules.brackets.iter().filter(|b| b.number < 6) {
        let ratio = b.apportionment.cbs.value() / b.apportionment.ibs.value();
        assert!(
            (dec!(86)..=dec!(93)).contains(&ratio),
            "annex {:?}, bracket {}: {ratio}",
            b.annex,
            b.number
        );
    }
}

/// Where the cap starts, both splits must give practically the same CBS, IBS and ISS.
#[test]
fn iss_cap_starts_without_a_jump() {
    let rules = rules();
    let capped: Vec<_> = rules
        .brackets
        .iter()
        .filter_map(|b| b.iss_cap.map(|cap| (b, cap)))
        .collect();
    let where_: Vec<_> = capped.iter().map(|(b, _)| (b.annex, b.number)).collect();
    assert_eq!(where_, [(Annex::III, 5), (Annex::IV, 5)]);

    for (b, cap) in capped {
        let usual = b.apportionment;
        let under_cap = cap.apportionment(cap.above).expect("computes");
        let iss = |share: Option<Fraction>| share.expect("ISS share");
        for (before, after) in [
            (usual.cbs, under_cap.cbs),
            (usual.ibs, under_cap.ibs),
            (iss(usual.icms_iss), iss(under_cap.icms_iss)),
        ] {
            let jump = (before.value() - after.value()).abs();
            assert!(jump < dec!(0.0001), "annex {:?}: {before} {after}", b.annex);
        }
    }
}

/// Annex V has no cap because its ISS never passes 5% inside the sublimit.
#[test]
fn iss_stays_within_5_percent_up_to_the_sublimit() {
    let rules = rules();
    for annex in [Annex::III, Annex::IV, Annex::V] {
        for b in &of(&rules, annex)[..5] {
            let eff = effective_rate(&rules, annex, b.rbt12_limit).expect("computes");
            let iss = eff.rate.value() * eff.apportionment.icms_iss.expect("ISS").value();
            assert!(iss.round_dp(10) <= dec!(0.05), "annex {annex:?}: {iss}");
        }
    }
}

#[test]
fn effective_rates_calculated_by_hand() {
    let rules = rules();
    for (annex, rbt12, bracket, percent) in [
        (Annex::I, dec!(120000), 1, dec!(4)),
        // (500,000 × 9.5% − 13,860) ÷ 500,000
        (Annex::I, dec!(500000), 3, dec!(6.728)),
        // (1,000,000 × 11.2% − 22,500) ÷ 1,000,000
        (Annex::II, dec!(1000000), 4, dec!(8.95)),
        // (300,000 × 11.2% − 9,360) ÷ 300,000
        (Annex::III, dec!(300000), 2, dec!(8.08)),
        // (2,500,000 × 22% − 183,780) ÷ 2,500,000
        (Annex::IV, dec!(2500000), 5, dec!(14.6488)),
        // (200,000 × 18% − 4,500) ÷ 200,000
        (Annex::V, dec!(200000), 2, dec!(15.75)),
    ] {
        let eff = effective_rate(&rules, annex, Money::new(rbt12)).expect("computes");
        assert_eq!(eff.bracket, bracket, "annex {annex:?}");
        assert_eq!(eff.rate, TaxRate::from_percent(percent).expect("rate"));
    }
    let above = Money::new(dec!(3600000.01));
    let error = effective_rate(&rules, Annex::I, above).expect_err("above the sublimit");
    assert_eq!(error.code(), "RBT12_ABOVE_SUBLIMIT");
}
