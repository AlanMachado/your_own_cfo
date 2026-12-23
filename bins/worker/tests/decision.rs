//! The accountant's decision over a stored comparison (RN-16), against a real Postgres.

use engine::{Fraction, SimplesRegime};
use rust_decimal_macros::dec;
use uuid::Uuid;
use worker::decision::{self, Decision, DecisionWarning};
use worker::settings::{self, company_scope};
use worker::tasks::comparison;

mod common;
use common::env;
use common::reference::*;

/// The reference month compared for a semester. The hybrid regime is recommended, with
/// medium confidence and rules nobody validated.
async fn compared(env: &common::Env, company_id: Uuid) -> Uuid {
    let outcome = comparison::run(&env.pool, &january(company_id))
        .await
        .expect("compares");
    assert_eq!(outcome.comparison.recommendation, SimplesRegime::Hybrid);
    outcome.calculation_id
}

async fn decide(
    env: &common::Env,
    company_id: Uuid,
    over: Uuid,
    regime: SimplesRegime,
) -> Decision {
    decision::decide(
        &env.pool,
        company_id,
        over,
        regime,
        " Ana ",
        " agreed with the client ",
    )
    .await
    .expect("records")
}

#[tokio::test]
async fn decision_keeps_who_why_and_the_calculation() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let calculation = compared(&env, company.id).await;

    let made = decide(&env, company.id, calculation, SimplesRegime::Hybrid).await;

    assert_eq!(made.regime, SimplesRegime::Hybrid);
    assert_eq!(made.recommendation, SimplesRegime::Hybrid);
    assert_eq!(made.calculation_id, calculation);
    assert_eq!(made.semester_start, date(2090, 1, 1));
    assert_eq!(made.semester_end, date(2090, 6, 30));
    assert_eq!(made.decided_by, "Ana");
    assert_eq!(made.reason, "agreed with the client");
    assert!(made.in_force);
    assert_eq!(made.warnings, [DecisionWarning::RulesNotValidated]);
}

#[tokio::test]
async fn the_accountant_may_go_against_the_recommendation() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    // The typed RBT12 no longer matches the sales: low confidence.
    db::companies::set_rbt12(&env.pool, company.id, Some(dec!(175000)))
        .await
        .expect("rbt12");
    let calculation = compared(&env, company.id).await;

    let made = decide(&env, company.id, calculation, SimplesRegime::Pure).await;

    assert_eq!(made.regime, SimplesRegime::Pure);
    assert_eq!(made.recommendation, SimplesRegime::Hybrid);
    assert_eq!(
        made.warnings,
        [
            DecisionWarning::AgainstRecommendation,
            DecisionWarning::LowConfidence,
            DecisionWarning::RulesNotValidated,
        ]
    );
}

#[tokio::test]
async fn a_new_decision_replaces_the_one_of_the_same_semester_only() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let first_half = compared(&env, company.id).await;
    let second_half = comparison::run(
        &env.pool,
        &comparison::RecalculationPayload {
            rules_on: Some(date(2090, 7, 1)),
            ..january(company.id)
        },
    )
    .await
    .expect("compares")
    .calculation_id;

    decide(&env, company.id, first_half, SimplesRegime::Hybrid).await;
    decide(&env, company.id, second_half, SimplesRegime::Hybrid).await;
    decide(&env, company.id, first_half, SimplesRegime::Pure).await;

    let history = decision::history(&env.pool, company.id)
        .await
        .expect("reads");
    let shown: Vec<_> = history
        .iter()
        .map(|d| (d.semester_start, d.regime, d.in_force))
        .collect();
    assert_eq!(
        shown,
        [
            (date(2090, 1, 1), SimplesRegime::Pure, true),
            (date(2090, 7, 1), SimplesRegime::Hybrid, true),
            (date(2090, 1, 1), SimplesRegime::Hybrid, false),
        ]
    );
}

#[tokio::test]
async fn a_newer_recommendation_flags_the_decision() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let calculation = compared(&env, company.id).await;
    let made = decide(&env, company.id, calculation, SimplesRegime::Hybrid).await;
    assert!(
        !made
            .warnings
            .contains(&DecisionWarning::RecommendationChanged)
    );

    // A minimum gain above the R$ 2,436.00 of the hybrid regime turns it into the pure one.
    settings::change(&env.pool, company_scope(&company), "Ana", "policy", |s| {
        s.minimum_annual_gain = Some(brl(dec!(5000)));
        s.minimum_sales_coverage = Some(Fraction::ZERO);
    })
    .await
    .expect("changes");
    comparison::run(&env.pool, &january(company.id))
        .await
        .expect("compares");

    let history = decision::history(&env.pool, company.id)
        .await
        .expect("reads");
    // The decision still points at the calculation it was made over.
    assert_eq!(history[0].calculation_id, calculation);
    assert_eq!(history[0].recommendation, SimplesRegime::Hybrid);
    assert!(
        history[0]
            .warnings
            .contains(&DecisionWarning::RecommendationChanged)
    );
}

#[tokio::test]
async fn invalid_decisions_are_refused() {
    let Some(env) = env().await else { return };
    let company = reference_company(&env).await;
    let calculation = compared(&env, company.id).await;
    let other = reference_company(&env).await;
    let hybrid = SimplesRegime::Hybrid;

    for (company_id, over, by, reason) in [
        // Another company's calculation, one that does not exist, and blank fields.
        (other.id, calculation, "Ana", "reason"),
        (company.id, Uuid::new_v4(), "Ana", "reason"),
        (company.id, calculation, "  ", "reason"),
        (company.id, calculation, "Ana", ""),
    ] {
        decision::decide(&env.pool, company_id, over, hybrid, by, reason)
            .await
            .expect_err("refused");
    }
    // The database refuses another company's calculation on its own.
    db::decisions::append(
        &env.pool,
        &db::decisions::NewDecision {
            company_id: other.id,
            semester_start: date(2090, 1, 1),
            calculation_id: calculation,
            regime: "hybrid",
            decided_by: "Ana",
            reason: "reason",
        },
    )
    .await
    .expect_err("foreign key");

    for id in [company.id, other.id] {
        let history = decision::history(&env.pool, id).await.expect("reads");
        assert!(history.is_empty());
    }
}
