//! Execution of each job kind. In the initial structure they all still return
//! "not implemented", so the job ends as `failed` after its attempts.
//! Each one gets implemented in its own feature branch.

use anyhow::bail;
use job_queue::{Job, JobKind};

pub async fn execute(job: &Job) -> anyhow::Result<()> {
    match job.kind {
        JobKind::Import => import(job).await,
        JobKind::Recalculation => recalculate(job).await,
        JobKind::Report => report(job).await,
        JobKind::Purge => purge(job).await,
    }
}

/// Reads the ZIP from storage, runs each XML through `nfe_parser`, stores invoices and
/// installments, and enqueues a recalculation ("Importação de XMLs" flow in the technical analysis).
async fn import(_job: &Job) -> anyhow::Result<()> {
    bail!("import not implemented yet")
}

/// Aggregates the company's invoices, calls `engine::compare` and stores the calculation.
async fn recalculate(_job: &Job) -> anyhow::Result<()> {
    bail!("recalculation not implemented yet")
}

/// Renders the PDF of a stored calculation.
async fn report(_job: &Job) -> anyhow::Result<()> {
    bail!("report not implemented yet")
}

/// Deletes XMLs whose `keep_until` has passed, honoring extensions.
async fn purge(_job: &Job) -> anyhow::Result<()> {
    bail!("purge not implemented yet")
}
