use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::DbError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatchStatus {
    Pending,
    Running,
    Done,
    Failed,
}

impl BatchStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            BatchStatus::Pending => "pending",
            BatchStatus::Running => "running",
            BatchStatus::Done => "done",
            BatchStatus::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportBatch {
    pub id: Uuid,
    pub company_id: Uuid,
    /// Storage key of the uploaded ZIP.
    pub file_key: String,
    pub status: String,
}

/// One file that could not be imported, shown in the import summary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileError {
    pub file: String,
    pub code: String,
    pub message: String,
}

/// Running totals of an import batch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchCounters {
    pub total: i32,
    pub new_documents: i32,
    pub duplicated: i32,
    pub cancellations: i32,
    pub other_cnpj: i32,
    pub ignored: i32,
    pub failed: i32,
    pub errors: Vec<FileError>,
}

/// Storage key of the ZIP for a batch.
pub fn upload_key(batch_id: Uuid) -> String {
    format!("uploads/{batch_id}.zip")
}

/// Creates a pending batch. The ZIP must be uploaded to [`upload_key`] before the job runs.
pub async fn create_batch(pool: &PgPool, company_id: Uuid) -> Result<ImportBatch, DbError> {
    let id = Uuid::new_v4();
    let file_key = upload_key(id);
    Ok(sqlx::query_as!(
        ImportBatch,
        "INSERT INTO import_batch (id, company_id, file_key) VALUES ($1, $2, $3)
         RETURNING id, company_id, file_key, status",
        id,
        company_id,
        file_key
    )
    .fetch_one(pool)
    .await?)
}

pub async fn get_batch(pool: &PgPool, id: Uuid) -> Result<ImportBatch, DbError> {
    sqlx::query_as!(
        ImportBatch,
        "SELECT id, company_id, file_key, status FROM import_batch WHERE id = $1",
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound {
        entity: "import_batch",
        id,
    })
}

/// Marks the batch as running and clears counters, so a retried job starts clean.
pub async fn start_batch(pool: &PgPool, id: Uuid) -> Result<(), DbError> {
    sqlx::query!(
        "UPDATE import_batch
            SET status = 'running', total = 0, new_documents = 0, duplicated = 0,
                cancellations = 0, other_cnpj = 0, ignored = 0, failed = 0,
                errors = '[]', finished_at = NULL
          WHERE id = $1",
        id
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Saves counters, inside the same transaction as the documents they count.
pub async fn save_progress(
    conn: &mut PgConnection,
    id: Uuid,
    counters: &BatchCounters,
) -> Result<(), DbError> {
    let errors = serde_json::to_value(&counters.errors).unwrap_or_default();
    sqlx::query!(
        "UPDATE import_batch
            SET total = $2, new_documents = $3, duplicated = $4, cancellations = $5,
                other_cnpj = $6, ignored = $7, failed = $8, errors = $9
          WHERE id = $1",
        id,
        counters.total,
        counters.new_documents,
        counters.duplicated,
        counters.cancellations,
        counters.other_cnpj,
        counters.ignored,
        counters.failed,
        errors
    )
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn finish_batch(
    pool: &PgPool,
    id: Uuid,
    status: BatchStatus,
    counters: &BatchCounters,
) -> Result<(), DbError> {
    let mut conn = pool.acquire().await?;
    save_progress(&mut conn, id, counters).await?;
    sqlx::query!(
        "UPDATE import_batch SET status = $2, finished_at = now() WHERE id = $1",
        id,
        status.as_str()
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Batch status and counters, as stored.
pub async fn get_counters(pool: &PgPool, id: Uuid) -> Result<(String, BatchCounters), DbError> {
    let row = sqlx::query!(
        "SELECT status, total, new_documents, duplicated, cancellations, other_cnpj,
                ignored, failed, errors
           FROM import_batch WHERE id = $1",
        id
    )
    .fetch_optional(pool)
    .await?
    .ok_or(DbError::NotFound {
        entity: "import_batch",
        id,
    })?;
    let counters = BatchCounters {
        total: row.total,
        new_documents: row.new_documents,
        duplicated: row.duplicated,
        cancellations: row.cancellations,
        other_cnpj: row.other_cnpj,
        ignored: row.ignored,
        failed: row.failed,
        errors: serde_json::from_value(row.errors).unwrap_or_default(),
    };
    Ok((row.status, counters))
}
