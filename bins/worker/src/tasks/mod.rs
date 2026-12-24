//! Execution of each job kind.

pub mod comparison;
pub mod import;
pub mod report;

use anyhow::{Context, bail};
use db::PgPool;
use job_queue::{Job, JobKind};
use storage::BlobStore;

use crate::safe_zip::ZipLimits;

/// Runs one job. A trait so the queue loop can be tested without a database.
#[allow(async_fn_in_trait)]
pub trait TaskRunner {
    async fn execute(&self, job: &Job) -> anyhow::Result<()>;
}

/// Production runner, with the database and storage.
pub struct Tasks {
    pub pool: PgPool,
    pub store: BlobStore,
    pub zip_limits: ZipLimits,
}

impl TaskRunner for Tasks {
    async fn execute(&self, job: &Job) -> anyhow::Result<()> {
        match job.kind {
            JobKind::Import => {
                let payload: import::ImportPayload = serde_json::from_value(job.payload.clone())
                    .context("invalid import payload")?;
                import::run(
                    &self.pool,
                    &self.store,
                    payload.import_batch_id,
                    self.zip_limits,
                )
                .await?;
                Ok(())
            }
            JobKind::Recalculation => {
                let payload: comparison::RecalculationPayload =
                    serde_json::from_value(job.payload.clone())
                        .context("invalid recalculation payload")?;
                comparison::run(&self.pool, &payload).await?;
                Ok(())
            }
            JobKind::Report => {
                let payload: report::ReportPayload = serde_json::from_value(job.payload.clone())
                    .context("invalid report payload")?;
                report::run(&self.pool, &self.store, payload.calculation_id).await?;
                Ok(())
            }
            JobKind::Purge => bail!("purge not implemented yet"),
        }
    }
}
