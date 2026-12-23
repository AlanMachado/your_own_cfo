//! The regime accountants chose for each company and semester (RN-16).
//!
//! The table is append-only: the latest row of a semester is the decision in force.

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::DbError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDecision<'a> {
    pub company_id: Uuid,
    pub semester_start: NaiveDate,
    pub calculation_id: Uuid,
    /// `pure` or `hybrid`.
    pub regime: &'static str,
    pub decided_by: &'a str,
    pub reason: &'a str,
}

/// A decision next to what the linked calculation says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionRow {
    pub id: i64,
    pub semester_start: NaiveDate,
    pub calculation_id: Uuid,
    pub regime: String,
    pub decided_by: String,
    pub reason: String,
    pub created_at: DateTime<Utc>,
    /// No later decision for the same semester.
    pub in_force: bool,
    pub rules_validated: bool,
    /// As the engine wrote them in the calculation's result.
    pub recommendation: String,
    pub confidence: String,
    /// The calculation warned that the revenue sublimit is near.
    pub near_sublimit: bool,
    /// Recommendation of the newest comparison for the same semester.
    pub latest_recommendation: String,
}

pub async fn append(pool: &PgPool, d: &NewDecision<'_>) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar!(
        r#"INSERT INTO regime_decision
               (company_id, semester_start, calculation_id, regime, decided_by, reason)
           VALUES ($1, $2, $3, $4, $5, $6)
           RETURNING id"#,
        d.company_id,
        d.semester_start,
        d.calculation_id,
        d.regime,
        d.decided_by,
        d.reason
    )
    .fetch_one(pool)
    .await?)
}

/// Every decision of the company, latest first.
pub async fn history(pool: &PgPool, company_id: Uuid) -> Result<Vec<DecisionRow>, DbError> {
    Ok(sqlx::query_as!(
        DecisionRow,
        r#"SELECT d.id, d.semester_start, d.calculation_id, d.regime, d.decided_by, d.reason,
                  d.created_at,
                  NOT EXISTS (SELECT 1 FROM regime_decision later
                               WHERE later.company_id = d.company_id
                                 AND later.semester_start = d.semester_start
                                 AND later.id > d.id) AS "in_force!",
                  c.rules_validated,
                  c.result->>'recommendation' AS "recommendation!",
                  c.result->>'confidence' AS "confidence!",
                  coalesce(c.result->'warnings' ? 'NearSublimit', false) AS "near_sublimit!",
                  (SELECT n.result->>'recommendation' FROM calculation n
                    WHERE n.company_id = d.company_id AND n.kind = 'comparison'
                      AND (n.input->>'rules_on')::date >= d.semester_start
                      AND (n.input->>'rules_on')::date < d.semester_start + interval '6 months'
                    ORDER BY n.created_at DESC
                    LIMIT 1) AS "latest_recommendation!"
             FROM regime_decision d
             JOIN calculation c ON c.id = d.calculation_id
            WHERE d.company_id = $1
            ORDER BY d.id DESC"#,
        company_id
    )
    .fetch_all(pool)
    .await?)
}

/// The day whose rules a comparison of this company applied. `None` when the calculation does
/// not exist, belongs to another company or is not a comparison.
pub async fn comparison_rules_on(
    pool: &PgPool,
    company_id: Uuid,
    calculation_id: Uuid,
) -> Result<Option<NaiveDate>, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT (input->>'rules_on')::date AS "rules_on!" FROM calculation
            WHERE id = $1 AND company_id = $2 AND kind = 'comparison'
              AND input ? 'rules_on'"#,
        calculation_id,
        company_id
    )
    .fetch_optional(pool)
    .await?)
}
