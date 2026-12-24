//! Legal rule sets: CBS and IBS rates and Simples Nacional brackets, with validity dates.
//! Rows are plain decimals here; the worker turns them into `engine::Rules`.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};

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
    /// An accountant checked every number. Never set by a file, only by [`validate_rule_set`].
    #[serde(default)]
    pub validated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validated_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validated_on: Option<NaiveDate>,
    /// Revenue above which ICMS, ISS and IBS leave the DAS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revenue_sublimit: Option<Decimal>,
    /// Part of the CBS and IBS rates that each kind of reduction takes away (`0.6` = 60% less).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rate_reductions: BTreeMap<String, Decimal>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iss_cap: Option<IssCapRow>,
}

/// Cap on the ISS inside the DAS, for effective rates higher than `above`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssCapRow {
    pub above: Decimal,
    pub iss_rate: Decimal,
    /// Shares of the effective rate minus `iss_rate`.
    pub cbs_share: Decimal,
    pub ibs_share: Decimal,
}

/// Saves a rule set. Loading a version again updates it and its brackets while no accountant has
/// validated it; after that, the same content is accepted and a different one is refused.
///
/// Refuses a rule set whose validity overlaps another one's, so that exactly one is in force on
/// any date. `replaces` names the version this one takes the place of: it leaves force, and
/// stays stored because old calculations point to it.
pub async fn save_rule_set(
    pool: &PgPool,
    set: &RuleSet,
    replaces: Option<&str>,
) -> Result<RuleSet, DbError> {
    let mut tx = pool.begin().await?;
    // Serializes concurrent loads, so two overlapping sets cannot both pass the check.
    sqlx::query!("LOCK TABLE rule_set IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;

    let stored = sqlx::query!(
        r#"SELECT validated, replaced_by FROM rule_set WHERE version = $1"#,
        set.version
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(stored) = stored {
        let locked = |reason| DbError::RuleSetLocked {
            version: set.version.clone(),
            reason,
        };
        if stored.replaced_by.is_some() {
            return Err(locked("it was replaced"));
        }
        if stored.validated {
            return read(&mut tx, &set.version)
                .await?
                .filter(|current| same_content(current, set))
                .ok_or_else(|| locked("it was validated and the content is different"));
        }
    }

    if let Some(other) = sqlx::query_scalar!(
        r#"SELECT version FROM rule_set
            WHERE version <> $1
              AND version IS DISTINCT FROM $4
              AND replaced_by IS NULL
              AND effective_from <= coalesce($3, 'infinity'::date)
              AND coalesce(effective_to, 'infinity'::date) >= $2
            LIMIT 1"#,
        set.version,
        set.effective_from,
        set.effective_to,
        replaces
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
               (version, effective_from, effective_to, cbs_rate, ibs_rate, legal_source,
                test_rates, revenue_sublimit)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
           ON CONFLICT (version) DO UPDATE SET
               effective_from = EXCLUDED.effective_from, effective_to = EXCLUDED.effective_to,
               cbs_rate = EXCLUDED.cbs_rate, ibs_rate = EXCLUDED.ibs_rate,
               legal_source = EXCLUDED.legal_source, test_rates = EXCLUDED.test_rates,
               revenue_sublimit = EXCLUDED.revenue_sublimit"#,
        set.version,
        set.effective_from,
        set.effective_to,
        set.cbs_rate,
        set.ibs_rate,
        set.legal_source,
        set.test_rates,
        set.revenue_sublimit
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
        let cap = b.iss_cap.as_ref();
        sqlx::query!(
            r#"INSERT INTO simples_bracket
                   (rule_set_version, annex, number, rbt12_limit, nominal_rate, deduction,
                    cbs_share, ibs_share, icms_iss_share,
                    iss_cap_above, iss_cap_rate, iss_cap_cbs_share, iss_cap_ibs_share)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)"#,
            set.version,
            b.annex,
            b.number,
            b.rbt12_limit,
            b.nominal_rate,
            b.deduction,
            b.cbs_share,
            b.ibs_share,
            b.icms_iss_share,
            cap.map(|c| c.above),
            cap.map(|c| c.iss_rate),
            cap.map(|c| c.cbs_share),
            cap.map(|c| c.ibs_share)
        )
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query!(
        "DELETE FROM rate_reduction WHERE rule_set_version = $1",
        set.version
    )
    .execute(&mut *tx)
    .await?;
    for (kind, reduction) in &set.rate_reductions {
        sqlx::query!(
            "INSERT INTO rate_reduction (rule_set_version, kind, reduction) VALUES ($1, $2, $3)",
            set.version,
            kind,
            reduction
        )
        .execute(&mut *tx)
        .await?;
    }
    if let Some(old) = replaces {
        let replaced = sqlx::query!(
            r#"UPDATE rule_set SET replaced_by = $2
                WHERE version = $1 AND (replaced_by IS NULL OR replaced_by = $2)"#,
            old,
            set.version
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if replaced == 0 {
            return Err(DbError::RuleSetNotFound {
                version: old.to_owned(),
            });
        }
    }
    let saved = read(&mut tx, &set.version)
        .await?
        .ok_or_else(|| DbError::RuleSetNotFound {
            version: set.version.clone(),
        })?;
    tx.commit().await?;
    Ok(saved)
}

/// Whether two sets say the same law. Validation is not part of the content.
fn same_content(stored: &RuleSet, new: &RuleSet) -> bool {
    let content = |set: &RuleSet| {
        let mut set = set.clone();
        set.validated = false;
        set.validated_by = None;
        set.validated_on = None;
        set.brackets
            .sort_by(|a, b| (&a.annex, a.number).cmp(&(&b.annex, b.number)));
        set
    };
    content(stored) == content(new)
}

/// Records that an accountant checked every number of a rule set. From then on its content is
/// locked: a correction needs a new version that replaces it.
pub async fn validate_rule_set(
    pool: &PgPool,
    version: &str,
    by: &str,
    on: NaiveDate,
) -> Result<RuleSet, DbError> {
    let mut tx = pool.begin().await?;
    let stored = sqlx::query!(
        r#"SELECT validated, replaced_by FROM rule_set WHERE version = $1 FOR UPDATE"#,
        version
    )
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| DbError::RuleSetNotFound {
        version: version.to_owned(),
    })?;
    let locked = |reason| DbError::RuleSetLocked {
        version: version.to_owned(),
        reason,
    };
    if stored.replaced_by.is_some() {
        return Err(locked("it was replaced"));
    }
    if stored.validated {
        return Err(locked("it was already validated"));
    }
    sqlx::query!(
        r#"UPDATE rule_set SET validated = true, validated_by = $2, validated_on = $3
            WHERE version = $1"#,
        version,
        by,
        on
    )
    .execute(&mut *tx)
    .await?;
    let set = read(&mut tx, version)
        .await?
        .ok_or_else(|| DbError::RuleSetNotFound {
            version: version.to_owned(),
        })?;
    tx.commit().await?;
    Ok(set)
}

/// The rule set in force on `date`. `None` when no rule set covers the date.
pub async fn rule_set_on(pool: &PgPool, date: NaiveDate) -> Result<Option<RuleSet>, DbError> {
    let mut conn = pool.acquire().await?;
    let version = sqlx::query_scalar!(
        r#"SELECT version FROM rule_set
            WHERE replaced_by IS NULL
              AND effective_from <= $1 AND (effective_to IS NULL OR effective_to >= $1)
            ORDER BY effective_from DESC
            LIMIT 1"#,
        date
    )
    .fetch_optional(&mut *conn)
    .await?;
    match version {
        Some(version) => read(&mut conn, &version).await,
        None => Ok(None),
    }
}

async fn read(conn: &mut PgConnection, version: &str) -> Result<Option<RuleSet>, DbError> {
    let Some(h) = sqlx::query!(
        r#"SELECT version, effective_from, effective_to, cbs_rate, ibs_rate, legal_source, validated,
                  validated_by, validated_on, revenue_sublimit, test_rates
             FROM rule_set WHERE version = $1"#,
        version
    )
    .fetch_optional(&mut *conn)
    .await?
    else {
        return Ok(None);
    };
    let brackets = sqlx::query!(
        r#"SELECT annex, number, rbt12_limit, nominal_rate, deduction, cbs_share, ibs_share,
                  icms_iss_share, iss_cap_above, iss_cap_rate, iss_cap_cbs_share, iss_cap_ibs_share
             FROM simples_bracket
            WHERE rule_set_version = $1
            ORDER BY annex, number"#,
        version
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|b| BracketRow {
        annex: b.annex,
        number: b.number,
        rbt12_limit: b.rbt12_limit,
        nominal_rate: b.nominal_rate,
        deduction: b.deduction,
        cbs_share: b.cbs_share,
        ibs_share: b.ibs_share,
        icms_iss_share: b.icms_iss_share,
        // The table only accepts the four columns together.
        iss_cap: match (
            b.iss_cap_above,
            b.iss_cap_rate,
            b.iss_cap_cbs_share,
            b.iss_cap_ibs_share,
        ) {
            (Some(above), Some(iss_rate), Some(cbs_share), Some(ibs_share)) => Some(IssCapRow {
                above,
                iss_rate,
                cbs_share,
                ibs_share,
            }),
            _ => None,
        },
    })
    .collect();
    let rate_reductions = sqlx::query!(
        "SELECT kind, reduction FROM rate_reduction WHERE rule_set_version = $1",
        version
    )
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| (r.kind, r.reduction))
    .collect();
    Ok(Some(RuleSet {
        version: h.version,
        effective_from: h.effective_from,
        effective_to: h.effective_to,
        cbs_rate: h.cbs_rate,
        ibs_rate: h.ibs_rate,
        legal_source: h.legal_source,
        validated: h.validated,
        validated_by: h.validated_by,
        validated_on: h.validated_on,
        revenue_sublimit: h.revenue_sublimit,
        rate_reductions,
        test_rates: h.test_rates,
        brackets,
    }))
}

/// Every test period, oldest first.
pub async fn test_rates(pool: &PgPool) -> Result<Vec<TestRates>, DbError> {
    Ok(sqlx::query_as!(
        TestRates,
        r#"SELECT effective_from, effective_to, cbs_rate, ibs_rate
             FROM rule_set WHERE test_rates AND replaced_by IS NULL ORDER BY effective_from"#
    )
    .fetch_all(pool)
    .await?)
}
