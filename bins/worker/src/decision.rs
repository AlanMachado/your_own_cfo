//! The accountant's final decision (RN-16): which regime a company takes in a semester, over
//! which calculation, who decided and why. The system recommends; the accountant decides.
//!
//! Recording a decision does not file the option: that is still done at the Simples Nacional
//! portal, within the legal window.

use anyhow::{Context, bail};
use chrono::{DateTime, NaiveDate, Utc};
use db::PgPool;
use db::decisions::{DecisionRow, NewDecision};
use engine::{Confidence, SimplesRegime};
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::tasks::comparison::semester_of;

/// What the accountant should know about a decision. None of them blocks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DecisionWarning {
    AgainstRecommendation,
    LowConfidence,
    /// The calculation used legal rules no accountant has checked.
    RulesNotValidated,
    /// The RBT12 is close to the revenue sublimit, so the company may leave the situation the
    /// comparison describes.
    NearSublimit,
    /// A newer comparison for the same semester recommends the other regime.
    RecommendationChanged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub id: i64,
    pub semester_start: NaiveDate,
    pub semester_end: NaiveDate,
    pub regime: SimplesRegime,
    pub recommendation: SimplesRegime,
    pub confidence: Confidence,
    pub calculation_id: Uuid,
    pub decided_by: String,
    pub reason: String,
    pub decided_at: DateTime<Utc>,
    /// `false` when a later decision replaced this one.
    pub in_force: bool,
    pub warnings: Vec<DecisionWarning>,
}

fn regime_code(regime: SimplesRegime) -> &'static str {
    match regime {
        SimplesRegime::Pure => "pure",
        SimplesRegime::Hybrid => "hybrid",
    }
}

fn regime_from_code(code: &str) -> anyhow::Result<SimplesRegime> {
    match code {
        "pure" => Ok(SimplesRegime::Pure),
        "hybrid" => Ok(SimplesRegime::Hybrid),
        other => bail!("unknown regime {other}"),
    }
}

/// Reads an enum the engine wrote in a stored result.
fn stored<T: DeserializeOwned>(value: String) -> anyhow::Result<T> {
    serde_json::from_value(serde_json::Value::String(value)).context("stored calculation")
}

impl TryFrom<DecisionRow> for Decision {
    type Error = anyhow::Error;

    fn try_from(row: DecisionRow) -> anyhow::Result<Self> {
        let regime = regime_from_code(&row.regime)?;
        let recommendation: SimplesRegime = stored(row.recommendation)?;
        let confidence: Confidence = stored(row.confidence)?;
        let latest: SimplesRegime = stored(row.latest_recommendation)?;
        let warnings = [
            (
                regime != recommendation,
                DecisionWarning::AgainstRecommendation,
            ),
            (
                confidence == Confidence::Low,
                DecisionWarning::LowConfidence,
            ),
            (!row.rules_validated, DecisionWarning::RulesNotValidated),
            (row.near_sublimit, DecisionWarning::NearSublimit),
            (
                latest != recommendation,
                DecisionWarning::RecommendationChanged,
            ),
        ]
        .into_iter()
        .filter_map(|(applies, warning)| applies.then_some(warning))
        .collect();
        Ok(Decision {
            id: row.id,
            semester_start: row.semester_start,
            semester_end: semester_of(row.semester_start).1,
            regime,
            recommendation,
            confidence,
            calculation_id: row.calculation_id,
            decided_by: row.decided_by,
            reason: row.reason,
            decided_at: row.created_at,
            in_force: row.in_force,
            warnings,
        })
    }
}

/// Records the regime chosen over a comparison. The semester is the one the comparison was
/// made for. A new decision for the same semester replaces the previous one, which stays in
/// the history.
pub async fn decide(
    pool: &PgPool,
    company_id: Uuid,
    calculation_id: Uuid,
    regime: SimplesRegime,
    decided_by: &str,
    reason: &str,
) -> anyhow::Result<Decision> {
    if decided_by.trim().is_empty() || reason.trim().is_empty() {
        bail!("a decision needs who made it and the reason");
    }
    let rules_on = db::decisions::comparison_rules_on(pool, company_id, calculation_id)
        .await?
        .with_context(|| format!("company {company_id} has no comparison {calculation_id}"))?;
    let id = db::decisions::append(
        pool,
        &NewDecision {
            company_id,
            semester_start: semester_of(rules_on).0,
            calculation_id,
            regime: regime_code(regime),
            decided_by: decided_by.trim(),
            reason: reason.trim(),
        },
    )
    .await?;
    history(pool, company_id)
        .await?
        .into_iter()
        .find(|d| d.id == id)
        .context("the decision just recorded was not found")
}

/// Every decision of the company, latest first.
pub async fn history(pool: &PgPool, company_id: Uuid) -> anyhow::Result<Vec<Decision>> {
    db::decisions::history(pool, company_id)
        .await?
        .into_iter()
        .map(Decision::try_from)
        .collect()
}
