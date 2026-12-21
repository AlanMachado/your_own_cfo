use sqlx::PgPool;
use uuid::Uuid;

use crate::DbError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Company {
    pub id: Uuid,
    pub office_id: Uuid,
    pub cnpj: String,
    pub legal_name: String,
    pub annex: String,
    /// Due date for invoices without installments (e.g. NFS-e), in days after issue.
    pub default_due_days: i16,
}

/// Returns the office with this name, creating it if needed. Used by development tooling;
/// real offices are created at sign-up.
pub async fn find_or_create_office(pool: &PgPool, name: &str) -> Result<Uuid, DbError> {
    if let Some(id) = sqlx::query_scalar!("SELECT id FROM office WHERE name = $1 LIMIT 1", name)
        .fetch_optional(pool)
        .await?
    {
        return Ok(id);
    }
    Ok(
        sqlx::query_scalar!("INSERT INTO office (name) VALUES ($1) RETURNING id", name)
            .fetch_one(pool)
            .await?,
    )
}

/// Creates the company, or updates its name and annex if the CNPJ already exists in the office.
pub async fn upsert_company(
    pool: &PgPool,
    office_id: Uuid,
    cnpj: &str,
    legal_name: &str,
    annex: &str,
) -> Result<Company, DbError> {
    Ok(sqlx::query_as!(
        Company,
        r#"INSERT INTO company (office_id, cnpj, legal_name, annex)
           VALUES ($1, $2, $3, $4)
           ON CONFLICT (office_id, cnpj)
           DO UPDATE SET legal_name = EXCLUDED.legal_name, annex = EXCLUDED.annex
           RETURNING id, office_id, cnpj, legal_name, annex, default_due_days"#,
        office_id,
        cnpj,
        legal_name,
        annex
    )
    .fetch_one(pool)
    .await?)
}

pub async fn get_company(pool: &PgPool, id: Uuid) -> Result<Company, DbError> {
    sqlx::query_as!(
        Company,
        "SELECT id, office_id, cnpj, legal_name, annex, default_due_days FROM company WHERE id = $1",
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound {
        entity: "company",
        id,
    })
}
