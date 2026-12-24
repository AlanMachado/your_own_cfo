//! Loading, validating and replacing legal rule sets, against a real Postgres.

use chrono::{Days, NaiveDate, Utc};
use db::DbError;
use db::rules::{IssCapRow, RuleSet, rule_set_on};
use rust_decimal_macros::dec;
use uuid::Uuid;
use worker::tasks::comparison::{load_rules, validate_rules};

mod common;
use common::env;
use common::reference::{date, test_rules};

/// A one-day rule set on a random day of a distant future, so that tests and repeated runs on
/// the same database do not overlap.
fn new_set() -> RuleSet {
    let id = Uuid::new_v4();
    let day = date(3000, 1, 1) + Days::new(u64::from(id.as_fields().0) % 2_000_000);
    let mut set = test_rules();
    set.version = format!("test-{}", id.simple());
    set.effective_from = day;
    set.effective_to = Some(day);
    set.revenue_sublimit = Some(dec!(3600000));
    let bracket = &mut set.brackets[0];
    bracket.annex = "III".into();
    bracket.iss_cap = Some(IssCapRow {
        above: dec!(0.1492537),
        iss_rate: dec!(0.05),
        cbs_share: dec!(0.232),
        ibs_share: dec!(0.0026),
    });
    set.brackets.truncate(1);
    set
}

fn json(set: &RuleSet) -> String {
    serde_json::to_string(set).expect("serializes")
}

fn code(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<DbError>().map(DbError::code)
}

fn signed_on() -> NaiveDate {
    date(2027, 1, 5).min(Utc::now().date_naive())
}

#[tokio::test]
async fn stores_every_field_of_a_rule_set() {
    let Some(env) = env().await else { return };
    let set = new_set();
    let saved = load_rules(&env.pool, &json(&set), None)
        .await
        .expect("loads");
    assert_eq!(saved, set);
    let in_force = rule_set_on(&env.pool, set.effective_from)
        .await
        .expect("reads");
    assert_eq!(in_force, Some(set));
}

#[tokio::test]
async fn a_draft_changes_and_a_validated_set_does_not() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    let mut set = new_set();
    load_rules(pool, &json(&set), None).await.expect("loads");
    set.brackets[0].nominal_rate = dec!(0.05);
    set.rate_reductions.remove("regulated_professions");
    load_rules(pool, &json(&set), None)
        .await
        .expect("a draft can be corrected");

    let validated = validate_rules(pool, &set.version, " Ana, CRC 1 ", signed_on())
        .await
        .expect("validates");
    assert!(validated.validated);
    assert_eq!(validated.validated_by.as_deref(), Some("Ana, CRC 1"));
    assert_eq!(validated.validated_on, Some(signed_on()));

    // The same file again is harmless and keeps the validation.
    let again = load_rules(pool, &json(&set), None).await.expect("same");
    assert_eq!(again, validated);

    let mut changed = [set.clone(), set.clone()];
    changed[0].brackets[0].nominal_rate = dec!(0.06);
    changed[1]
        .rate_reductions
        .insert("essential_items".into(), dec!(0.5));
    for other in changed {
        let error = load_rules(pool, &json(&other), None)
            .await
            .expect_err("locked");
        assert_eq!(code(&error), Some("RULE_SET_LOCKED"));
    }
    let error = validate_rules(pool, &set.version, "Bia", signed_on())
        .await
        .expect_err("already validated");
    assert_eq!(code(&error), Some("RULE_SET_LOCKED"));
}

#[tokio::test]
async fn a_correction_replaces_a_validated_set() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;
    let old = new_set();
    load_rules(pool, &json(&old), None).await.expect("loads");
    validate_rules(pool, &old.version, "Ana", signed_on())
        .await
        .expect("validates");

    let mut new = old.clone();
    new.version = format!("{}-fix", old.version);
    new.cbs_rate = dec!(0.088);
    let error = load_rules(pool, &json(&new), None)
        .await
        .expect_err("overlaps");
    assert_eq!(code(&error), Some("RULE_SET_OVERLAP"));

    load_rules(pool, &json(&new), Some(&old.version))
        .await
        .expect("replaces");
    let in_force = rule_set_on(pool, old.effective_from)
        .await
        .expect("reads")
        .expect("in force");
    assert_eq!(in_force.version, new.version);
    // The validation was of the old numbers.
    assert!(!in_force.validated);

    let error = load_rules(pool, &json(&old), None)
        .await
        .expect_err("replaced");
    assert_eq!(code(&error), Some("RULE_SET_LOCKED"));
}

#[tokio::test]
async fn refuses_bad_files_and_validations() {
    let Some(env) = env().await else { return };
    let pool = &env.pool;

    // A file cannot validate itself.
    let mut set = new_set();
    set.validated = true;
    load_rules(pool, &json(&set), None)
        .await
        .expect_err("claims to be validated");

    // Shares above 100%.
    let mut set = new_set();
    set.brackets[0].cbs_share = dec!(0.99);
    load_rules(pool, &json(&set), None)
        .await
        .expect_err("inconsistent");

    // A reduction the engine does not know would never apply.
    let mut set = new_set();
    set.rate_reductions.insert("restaurants".into(), dec!(0.4));
    load_rules(pool, &json(&set), None)
        .await
        .expect_err("unknown reduction");

    let set = new_set();
    let error = load_rules(pool, &json(&set), Some("test-missing"))
        .await
        .expect_err("replaces nothing");
    assert_eq!(code(&error), Some("RULE_SET_NOT_FOUND"));
    // Nothing was saved by the failed replacement.
    let error = validate_rules(pool, &set.version, "Ana", signed_on())
        .await
        .expect_err("does not exist");
    assert_eq!(code(&error), Some("RULE_SET_NOT_FOUND"));

    load_rules(pool, &json(&set), None).await.expect("loads");
    validate_rules(pool, &set.version, " ", signed_on())
        .await
        .expect_err("blank name");
    let tomorrow_or_later = Utc::now().date_naive() + Days::new(2);
    validate_rules(pool, &set.version, "Ana", tomorrow_or_later)
        .await
        .expect_err("future date");
}
