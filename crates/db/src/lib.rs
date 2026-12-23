//! Database access. Every query is checked at compile time against the schema
//! (`sqlx::query!` with the offline data in `.sqlx/`).
//!
//! After changing any SQL, regenerate the offline data with a migrated database:
//! `cargo sqlx prepare --workspace` (see CLAUDE.md).

pub mod companies;
pub mod comparison;
pub mod decisions;
pub mod documents;
pub mod imports;
pub mod reports;
pub mod rules;
pub mod settings;

use sqlx::postgres::PgPoolOptions;
use thiserror::Error;
use uuid::Uuid;

pub use sqlx::{PgConnection, PgPool, Postgres, Transaction};

#[derive(Debug, Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),

    #[error("migration error: {0}")]
    Migration(#[from] sqlx::migrate::MigrateError),

    #[error("{entity} {id} not found")]
    NotFound { entity: &'static str, id: Uuid },

    #[error("rule set {version} overlaps rule set {other} in force on the same dates")]
    RuleSetOverlap { version: String, other: String },

    #[error("rule set {version} not found")]
    RuleSetNotFound { version: String },

    #[error("rule set {version} cannot change: {reason}")]
    RuleSetLocked {
        version: String,
        reason: &'static str,
    },
}

impl DbError {
    /// Stable code, used in logs and API responses.
    pub fn code(&self) -> &'static str {
        match self {
            DbError::Database(_) => "DATABASE_ERROR",
            DbError::Migration(_) => "MIGRATION_ERROR",
            DbError::NotFound { .. } => "NOT_FOUND",
            DbError::RuleSetOverlap { .. } => "RULE_SET_OVERLAP",
            DbError::RuleSetNotFound { .. } => "RULE_SET_NOT_FOUND",
            DbError::RuleSetLocked { .. } => "RULE_SET_LOCKED",
        }
    }
}

pub async fn connect(url: &str) -> Result<PgPool, DbError> {
    Ok(PgPoolOptions::new().max_connections(5).connect(url).await?)
}

/// Applies the SQL files in `migrations/` that have not run yet.
pub async fn migrate(pool: &PgPool) -> Result<(), DbError> {
    sqlx::migrate!("../../migrations").run(pool).await?;
    Ok(())
}
