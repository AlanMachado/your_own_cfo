//! Data for the regime comparison: invoices of a period, customer classification and
//! stored calculations (RN-13).

use chrono::{DateTime, FixedOffset, NaiveDate};
use rust_decimal::Decimal;
use sqlx::PgPool;
use uuid::Uuid;

use crate::DbError;

/// A non-cancelled invoice of the period, with only what the comparison needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeriodDocument {
    pub direction: String,
    pub purpose: String,
    pub total: Decimal,
    pub revenue: Decimal,
    pub cbs: Decimal,
    pub ibs: Decimal,
    pub simples_cbs: Decimal,
    pub simples_ibs: Decimal,
    pub issuer_cnpj: String,
    pub issuer_crt: Option<i16>,
    pub issuer_ibs_cbs_regime: Option<i16>,
    pub recipient_tax_id: Option<String>,
    pub recipient_kind: Option<String>,
}

/// Non-cancelled invoices issued in `[from, to)`.
pub async fn period_documents(
    pool: &PgPool,
    company_id: Uuid,
    from: DateTime<FixedOffset>,
    to: DateTime<FixedOffset>,
) -> Result<Vec<PeriodDocument>, DbError> {
    Ok(sqlx::query_as!(
        PeriodDocument,
        r#"SELECT direction, purpose, total, revenue, cbs, ibs, simples_cbs, simples_ibs,
                  issuer_cnpj, issuer_crt, issuer_ibs_cbs_regime, recipient_tax_id, recipient_kind
             FROM fiscal_document
            WHERE company_id = $1 AND NOT cancelled AND issued_at >= $2 AND issued_at < $3
            ORDER BY issued_at, access_key"#,
        company_id,
        from,
        to
    )
    .fetch_all(pool)
    .await?)
}

/// Gross revenue issued in `[from, to)`, less the sales returned in the same window, and how
/// many invoices it covers. Cancelled invoices are left out.
pub async fn revenue_total(
    pool: &PgPool,
    company_id: Uuid,
    from: DateTime<FixedOffset>,
    to: DateTime<FixedOffset>,
) -> Result<(Decimal, i64), DbError> {
    let row = sqlx::query!(
        r#"SELECT greatest(coalesce(sum(CASE direction WHEN 'outbound' THEN revenue ELSE -revenue END), 0), 0)
                      AS "total!",
                  count(*) AS "count!"
             FROM fiscal_document
            WHERE company_id = $1 AND NOT cancelled AND issued_at >= $2 AND issued_at < $3
              AND ((direction = 'outbound' AND purpose IN ('normal', 'complementary'))
                OR (direction = 'inbound' AND purpose = 'return'))"#,
        company_id,
        from,
        to
    )
    .fetch_one(pool)
    .await?;
    Ok((row.total, row.count))
}

/// A CNPJ customer the accountant classified by hand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomerClassification {
    pub customer_cnpj: String,
    /// `standard` or `simples`.
    pub regime: String,
}

pub async fn customer_classifications(
    pool: &PgPool,
    company_id: Uuid,
) -> Result<Vec<CustomerClassification>, DbError> {
    Ok(sqlx::query_as!(
        CustomerClassification,
        r#"SELECT customer_cnpj AS "customer_cnpj!", regime FROM customer_classification
            WHERE company_id = $1 ORDER BY customer_cnpj"#,
        company_id
    )
    .fetch_all(pool)
    .await?)
}

/// Marks a CNPJ customer as `standard` or `simples` regime.
pub async fn classify_customer(
    pool: &PgPool,
    company_id: Uuid,
    customer_cnpj: &str,
    regime: &str,
) -> Result<(), DbError> {
    sqlx::query!(
        r#"INSERT INTO customer_classification (company_id, customer_cnpj, regime)
           VALUES ($1, $2, $3)
           ON CONFLICT (company_id, customer_cnpj)
           DO UPDATE SET regime = EXCLUDED.regime, updated_at = now()"#,
        company_id,
        customer_cnpj,
        regime
    )
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub struct NewCalculation {
    pub company_id: Uuid,
    pub period_from: NaiveDate,
    pub period_to: NaiveDate,
    pub rules_version: String,
    pub rules_validated: bool,
    pub engine_version: String,
    pub input: serde_json::Value,
    pub result: serde_json::Value,
}

pub async fn save_comparison(pool: &PgPool, c: &NewCalculation) -> Result<Uuid, DbError> {
    Ok(sqlx::query_scalar!(
        r#"INSERT INTO calculation
               (company_id, kind, period_from, period_to, rules_version, rules_validated,
                engine_version, input, result)
           VALUES ($1, 'comparison', $2, $3, $4, $5, $6, $7, $8)
           RETURNING id"#,
        c.company_id,
        c.period_from,
        c.period_to,
        c.rules_version,
        c.rules_validated,
        c.engine_version,
        c.input,
        c.result
    )
    .fetch_one(pool)
    .await?)
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredCalculation {
    pub id: Uuid,
    pub rules_version: String,
    pub rules_validated: bool,
    pub input: serde_json::Value,
    pub result: serde_json::Value,
}

/// The company's most recent comparison.
pub async fn latest_comparison(
    pool: &PgPool,
    company_id: Uuid,
) -> Result<Option<StoredCalculation>, DbError> {
    Ok(sqlx::query_as!(
        StoredCalculation,
        r#"SELECT id, rules_version, rules_validated, input, result
             FROM calculation
            WHERE company_id = $1 AND kind = 'comparison'
            ORDER BY created_at DESC
            LIMIT 1"#,
        company_id
    )
    .fetch_optional(pool)
    .await?)
}
