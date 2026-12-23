//! Worker job queue, stored in the `job` table of the application's own Postgres.
//!
//! Several workers can consume the same queue: each one claims a job with
//! `FOR UPDATE SKIP LOCKED`, so no job is ever taken twice.

mod memory;
mod postgres;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use memory::{InMemoryJobQueue, JobStatus};
pub use postgres::PgJobQueue;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JobKind {
    /// Read a ZIP of XMLs and store the invoices.
    Import,
    /// Recalculate a company's comparison and cash position.
    Recalculation,
    /// Render the PDF of a stored calculation.
    Report,
    /// Delete XMLs whose legal retention period has ended.
    Purge,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            JobKind::Import => "import",
            JobKind::Recalculation => "recalculation",
            JobKind::Report => "report",
            JobKind::Purge => "purge",
        }
    }
}

impl fmt::Display for JobKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobKind {
    type Err = QueueError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "import" => Ok(JobKind::Import),
            "recalculation" => Ok(JobKind::Recalculation),
            "report" => Ok(JobKind::Report),
            "purge" => Ok(JobKind::Purge),
            other => Err(QueueError::UnknownKind(other.to_owned())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewJob {
    pub kind: JobKind,
    pub payload: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub kind: JobKind,
    pub payload: serde_json::Value,
    /// How many times the job has been claimed, including the current one.
    pub attempts: i16,
}

#[derive(Debug, Error)]
pub enum QueueError {
    #[error("unknown job kind: {0}")]
    UnknownKind(String),

    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
}

impl QueueError {
    /// Stable code, used in logs and alerts.
    pub fn code(&self) -> &'static str {
        match self {
            QueueError::UnknownKind(_) => "UNKNOWN_JOB_KIND",
            QueueError::Database(_) => "DATABASE_ERROR",
        }
    }
}

/// Queue operations. Implemented for Postgres (production) and in memory (tests).
#[allow(async_fn_in_trait)]
pub trait JobQueue {
    async fn enqueue(&self, job: NewJob) -> Result<i64, QueueError>;

    /// Claims the next job that is ready to run, if any.
    async fn claim(&self) -> Result<Option<Job>, QueueError>;

    async fn complete(&self, id: i64) -> Result<(), QueueError>;

    /// Records a failure. The job goes back to the queue with a growing delay until the attempt
    /// limit; after that its status becomes `failed`.
    async fn fail(&self, id: i64, error: &str) -> Result<(), QueueError>;

    /// Records a failure that trying again cannot solve: the status becomes `failed` at once.
    async fn reject(&self, id: i64, error: &str) -> Result<(), QueueError>;
}

/// Delay before the next attempt: 30 s × number of attempts.
pub fn retry_delay_secs(attempts: i16) -> i64 {
    30 * i64::from(attempts.max(1))
}
