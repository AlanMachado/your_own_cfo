//! What a report needs to know about a stored calculation.

use chrono::{DateTime, NaiveDate, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::DbError;

/// A comparison with the names and the legal rules around it. The numbers come only from
/// `input` and `result`, as they were stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportSource {
    pub company_id: Uuid,
    pub office_name: String,
    pub company_name: String,
    pub company_cnpj: String,
    pub period_from: NaiveDate,
    pub period_to: NaiveDate,
    pub engine_version: String,
    pub input: serde_json::Value,
    pub result: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub rules_version: String,
    /// Whether the rules were validated when the calculation ran.
    pub rules_validated: bool,
    pub legal_source: String,
    pub revenue_sublimit: Option<rust_decimal::Decimal>,
    pub validated_by: Option<String>,
    pub validated_on: Option<NaiveDate>,
}

pub async fn comparison_source(
    pool: &PgPool,
    calculation_id: Uuid,
) -> Result<ReportSource, DbError> {
    sqlx::query_as!(
        ReportSource,
        r#"SELECT c.company_id, o.name AS office_name, co.legal_name AS company_name,
                  co.cnpj AS "company_cnpj!", c.period_from, c.period_to, c.engine_version,
                  c.input, c.result, c.created_at, c.rules_version, c.rules_validated,
                  r.legal_source, r.revenue_sublimit, r.validated_by, r.validated_on
             FROM calculation c
             JOIN company co ON co.id = c.company_id
             JOIN office o ON o.id = co.office_id
             JOIN rule_set r ON r.version = c.rules_version
            WHERE c.id = $1 AND c.kind = 'comparison'"#,
        calculation_id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound {
        entity: "comparison",
        id: calculation_id,
    })
}
