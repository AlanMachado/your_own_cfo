use chrono::NaiveDate;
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
    /// RBT12 typed by the accountant; `None` = computed from the invoices.
    pub rbt12: Option<rust_decimal::Decimal>,
    /// Day the company was opened; `None` = the accountant did not inform it.
    pub activity_started_on: Option<NaiveDate>,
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
           RETURNING id, office_id, cnpj, legal_name, annex, rbt12, activity_started_on,
                  default_due_days"#,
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
        r#"SELECT id, office_id, cnpj, legal_name, annex, rbt12, activity_started_on,
                  default_due_days
             FROM company WHERE id = $1"#,
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound {
        entity: "company",
        id,
    })
}

/// Sets (or clears, with `None`) the RBT12 typed by the accountant.
pub async fn set_rbt12(
    pool: &PgPool,
    company_id: Uuid,
    rbt12: Option<rust_decimal::Decimal>,
) -> Result<(), DbError> {
    let source = rbt12.map(|_| "entered");
    sqlx::query!(
        "UPDATE company SET rbt12 = $2, rbt12_source = $3 WHERE id = $1",
        company_id,
        rbt12,
        source
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Sets (or clears, with `None`) the day the company was opened.
pub async fn set_activity_start(
    pool: &PgPool,
    company_id: Uuid,
    started_on: Option<NaiveDate>,
) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE company SET activity_started_on = $2 WHERE id = $1",
        company_id,
        started_on
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn find_company(
    pool: &PgPool,
    office_id: Uuid,
    cnpj: &str,
) -> Result<Option<Company>, DbError> {
    Ok(sqlx::query_as!(
        Company,
        r#"SELECT id, office_id, cnpj, legal_name, annex, rbt12, activity_started_on,
                  default_due_days
             FROM company WHERE office_id = $1 AND cnpj = $2"#,
        office_id,
        cnpj
    )
    .fetch_optional(pool)
    .await?)
}
