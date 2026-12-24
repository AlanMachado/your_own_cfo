use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{Postgres, Row, Transaction};

use crate::{Job, JobQueue, NewJob, QueueError};

const SQL_CLAIM: &str = "
    UPDATE job
       SET status = 'running', attempts = attempts + 1, updated_at = now()
     WHERE id = (
           SELECT id FROM job
            WHERE status = 'queued' AND run_at <= now()
            ORDER BY run_at, id
            FOR UPDATE SKIP LOCKED
            LIMIT 1)
 RETURNING id, kind, payload, attempts";

const SQL_FAIL: &str = "
    UPDATE job
       SET status = CASE WHEN attempts >= $3 THEN 'failed' ELSE 'queued' END,
           error = $2,
           run_at = now() + make_interval(secs => 30 * attempts),
           updated_at = now()
     WHERE id = $1";

const SQL_ENQUEUE: &str = "INSERT INTO job (kind, payload) VALUES ($1, $2) RETURNING id";

/// Queue in the `job` table (migration `0001_job.sql`).
#[derive(Clone, Debug)]
pub struct PgJobQueue {
    pool: PgPool,
    max_attempts: i16,
}

impl PgJobQueue {
    pub fn new(pool: PgPool, max_attempts: i16) -> Self {
        PgJobQueue { pool, max_attempts }
    }

    pub async fn connect(url: &str, max_attempts: i16) -> Result<Self, QueueError> {
        let pool = PgPoolOptions::new().max_connections(5).connect(url).await?;
        Ok(PgJobQueue::new(pool, max_attempts))
    }

    /// Enqueues inside an open transaction, together with other writes.
    pub async fn enqueue_in_tx(
        tx: &mut Transaction<'_, Postgres>,
        job: NewJob,
    ) -> Result<i64, QueueError> {
        let id = sqlx::query(SQL_ENQUEUE)
            .bind(job.kind.as_str())
            .bind(job.payload)
            .fetch_one(&mut **tx)
            .await?
            .try_get("id")?;
        Ok(id)
    }

    /// Puts back jobs stuck in `running` (e.g. after a worker crash).
    pub async fn requeue_stuck(&self, minutes: i32) -> Result<u64, QueueError> {
        let r = sqlx::query(
            "UPDATE job SET status = 'queued', updated_at = now()
              WHERE status = 'running' AND updated_at < now() - make_interval(mins => $1)",
        )
        .bind(minutes)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected())
    }
}

impl JobQueue for PgJobQueue {
    async fn enqueue(&self, job: NewJob) -> Result<i64, QueueError> {
        let id = sqlx::query(SQL_ENQUEUE)
            .bind(job.kind.as_str())
            .bind(job.payload)
            .fetch_one(&self.pool)
            .await?
            .try_get("id")?;
        Ok(id)
    }

    async fn claim(&self) -> Result<Option<Job>, QueueError> {
        let Some(row) = sqlx::query(SQL_CLAIM).fetch_optional(&self.pool).await? else {
            return Ok(None);
        };
        let kind: String = row.try_get("kind")?;
        Ok(Some(Job {
            id: row.try_get("id")?,
            kind: kind.parse()?,
            payload: row.try_get("payload")?,
            attempts: row.try_get("attempts")?,
        }))
    }

    async fn complete(&self, id: i64) -> Result<(), QueueError> {
        sqlx::query(
            "UPDATE job SET status = 'done', error = NULL, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn fail(&self, id: i64, error: &str) -> Result<(), QueueError> {
        sqlx::query(SQL_FAIL)
            .bind(id)
            .bind(error)
            .bind(self.max_attempts)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn reject(&self, id: i64, error: &str) -> Result<(), QueueError> {
        sqlx::query(
            "UPDATE job SET status = 'failed', error = $2, updated_at = now() WHERE id = $1",
        )
        .bind(id)
        .bind(error)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
