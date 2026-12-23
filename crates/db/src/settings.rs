//! History of the settings chosen by accountants, per office and per company.
//!
//! The table is append-only: the latest row of a scope is what is in force. The JSON is
//! `engine::SettingsOverride`; this crate only stores it.

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::DbError;

/// Where a choice applies. A company always belongs to an office.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsScope {
    pub office_id: Uuid,
    /// `None` = the office's default for all its companies.
    pub company_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsChange {
    pub id: i64,
    pub settings: serde_json::Value,
    pub changed_by: String,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

/// Settings in force for exactly this scope, without inheritance. `None` if never set.
pub async fn current(
    conn: &mut PgConnection,
    scope: SettingsScope,
) -> Result<Option<serde_json::Value>, DbError> {
    Ok(sqlx::query_scalar!(
        r#"SELECT settings FROM settings_change
            WHERE office_id = $1 AND company_id IS NOT DISTINCT FROM $2
            ORDER BY id DESC LIMIT 1"#,
        scope.office_id,
        scope.company_id
    )
    .fetch_optional(conn)
    .await?)
}

/// Makes other changes to the office's settings wait until this transaction ends, so that
/// reading the current settings and adding a new version cannot lose a concurrent change.
pub async fn lock_office(conn: &mut PgConnection, office_id: Uuid) -> Result<(), DbError> {
    sqlx::query_scalar!("SELECT id FROM office WHERE id = $1 FOR UPDATE", office_id)
        .fetch_optional(conn)
        .await?
        .ok_or(DbError::NotFound {
            entity: "office",
            id: office_id,
        })?;
    Ok(())
}

pub async fn append(
    conn: &mut PgConnection,
    scope: SettingsScope,
    settings: &serde_json::Value,
    changed_by: &str,
    reason: &str,
) -> Result<i64, DbError> {
    Ok(sqlx::query_scalar!(
        r#"INSERT INTO settings_change (office_id, company_id, settings, changed_by, reason)
           VALUES ($1, $2, $3, $4, $5)
           RETURNING id"#,
        scope.office_id,
        scope.company_id,
        settings,
        changed_by,
        reason
    )
    .fetch_one(conn)
    .await?)
}

/// Every version of this scope's settings, latest first.
pub async fn history(pool: &PgPool, scope: SettingsScope) -> Result<Vec<SettingsChange>, DbError> {
    Ok(sqlx::query_as!(
        SettingsChange,
        r#"SELECT id, settings, changed_by, reason, created_at FROM settings_change
            WHERE office_id = $1 AND company_id IS NOT DISTINCT FROM $2
            ORDER BY id DESC"#,
        scope.office_id,
        scope.company_id
    )
    .fetch_all(pool)
    .await?)
}
