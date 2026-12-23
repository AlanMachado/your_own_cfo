//! Legal rule sets: CBS and IBS rates and Simples Nacional brackets, with validity dates.
//! Rows are plain decimals here; the worker turns them into `engine::Rules`.

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

use crate::DbError;

/// A complete rule set, as stored and as read from a rules file.
/// Rates and shares are fractions (`0.104` = 10.4%), sent as strings in JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSet {
    pub version: String,
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub cbs_rate: Decimal,
    pub ibs_rate: Decimal,
    pub legal_source: String,
    pub validated: bool,
    /// CBS and IBS were only shown on invoices, not collected, as in 2026. Such a set has
    /// no brackets: it is used to read old invoices, never to compare regimes.
    #[serde(default)]
    pub test_rates: bool,
    #[serde(default)]
    pub brackets: Vec<BracketRow>,
}

/// Dates in which CBS and IBS were being tested, and the rates shown on invoices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRates {
    pub effective_from: NaiveDate,
    pub effective_to: Option<NaiveDate>,
    pub cbs_rate: Decimal,
    pub ibs_rate: Decimal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BracketRow {
    pub annex: String,
    pub number: i16,
    pub rbt12_limit: Decimal,
    pub nominal_rate: Decimal,
    pub deduction: Decimal,
    pub cbs_share: Decimal,
    pub ibs_share: Decimal,
    /// ICMS (annexes I and II) or ISS (III to V) share of the DAS.
    #[serde(default)]
    pub icms_iss_share: Option<Decimal>,
}

struct Header {
    version: String,
    effective_from: NaiveDate,
    effective_to: Option<NaiveDate>,
    cbs_rate: Decimal,
    ibs_rate: Decimal,
    legal_source: String,
    validated: bool,
    test_rates: bool,
}

/// Saves a rule set, replacing a previous one with the same version and its brackets.
/// Refuses a rule set whose validity overlaps another version's, so that exactly one
/// rule set is in force on any date.
pub async fn save_rule_set(pool: &PgPool, set: &RuleSet) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    // Serializes concurrent loads, so two overlapping sets cannot both pass the check.
    sqlx::query!("LOCK TABLE rule_set IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    if let Some(other) = sqlx::query_scalar!(
        r#"SELECT version FROM rule_set
            WHERE version <> $1
              AND effective_from <= coalesce($3, 'infinity'::date)
              AND coalesce(effective_to, 'infinity'::date) >= $2
            LIMIT 1"#,
        set.version,
        set.effective_from,
        set.effective_to
    )
    .fetch_optional(&mut *tx)
    .await?
    {
        return Err(DbError::RuleSetOverlap {
            version: set.version.clone(),
            other,
        });
    }
    sqlx::query!(
        r#"INSERT INTO rule_set
               (version, effective_from, effective_to, cbs_rate, ibs_rate, legal_source, validated,
                test_rates)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
           ON CONFLICT (version) DO UPDATE SET
               effective_from = EXCLUDED.effective_from, effective_to = EXCLUDED.effective_to,
               cbs_rate = EXCLUDED.cbs_rate, ibs_rate = EXCLUDED.ibs_rate,
               legal_source = EXCLUDED.legal_source, validated = EXCLUDED.validated,
               test_rates = EXCLUDED.test_rates"#,
        set.version,
        set.effective_from,
        set.effective_to,
        set.cbs_rate,
        set.ibs_rate,
        set.legal_source,
        set.validated,
        set.test_rates
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query!(
        "DELETE FROM simples_bracket WHERE rule_set_version = $1",
        set.version
    )
    .execute(&mut *tx)
    .await?;
    for b in &set.brackets {
        sqlx::query!(
            r#"INSERT INTO simples_bracket
                   (rule_set_version, annex, number, rbt12_limit, nominal_rate, deduction,
                    cbs_share, ibs_share, icms_iss_share)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)"#,
            set.version,
            b.annex,
            b.number,
            b.rbt12_limit,
            b.nominal_rate,
            b.deduction,
            b.cbs_share,
            b.ibs_share,
            b.icms_iss_share
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// The rule set in force on `date`: the latest one that started on or before it and has
/// not ended. `None` when no rule set covers the date.
pub async fn rule_set_on(pool: &PgPool, date: NaiveDate) -> Result<Option<RuleSet>, DbError> {
    let Some(h) = sqlx::query_as!(
        Header,
        r#"SELECT version, effective_from, effective_to, cbs_rate, ibs_rate, legal_source, validated,
                  test_rates
             FROM rule_set
            WHERE effective_from <= $1 AND (effective_to IS NULL OR effective_to >= $1)
            ORDER BY effective_from DESC
            LIMIT 1"#,
        date
    )
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    let brackets = sqlx::query_as!(
        BracketRow,
        r#"SELECT annex, number, rbt12_limit, nominal_rate, deduction, cbs_share, ibs_share,
                  icms_iss_share
             FROM simples_bracket
            WHERE rule_set_version = $1
            ORDER BY annex, number"#,
        h.version
    )
    .fetch_all(pool)
    .await?;
    Ok(Some(RuleSet {
        version: h.version,
        effective_from: h.effective_from,
        effective_to: h.effective_to,
        cbs_rate: h.cbs_rate,
        ibs_rate: h.ibs_rate,
        legal_source: h.legal_source,
        validated: h.validated,
        test_rates: h.test_rates,
        brackets,
    }))
}

/// Every test period, oldest first.
pub async fn test_rates(pool: &PgPool) -> Result<Vec<TestRates>, DbError> {
    Ok(sqlx::query_as!(
        TestRates,
        r#"SELECT effective_from, effective_to, cbs_rate, ibs_rate
             FROM rule_set WHERE test_rates ORDER BY effective_from"#
    )
    .fetch_all(pool)
    .await?)
}
