//! your_own_cfo worker: consumes the job queue and runs import, recalculation,
//! report rendering and XML purge jobs.

mod tasks;

use std::time::Duration;

use anyhow::Context;
use job_queue::{JobQueue, PgJobQueue, QueueError};
use tokio::sync::watch;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

/// Attempts before a job ends up with status `failed`.
const MAX_ATTEMPTS: i16 = 5;
/// Wait when the queue is empty.
const IDLE_WAIT: Duration = Duration::from_secs(2);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let url = std::env::var("DATABASE_URL").context("set DATABASE_URL")?;
    let queue = PgJobQueue::connect(&url, MAX_ATTEMPTS)
        .await
        .context("connect to Postgres")?;

    let requeued = queue.requeue_stuck(15).await?;
    if requeued > 0 {
        warn!(
            requeued,
            "jobs stuck in 'running' were put back in the queue"
        );
    }

    let (signal_stop, stop) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("stop signal received; finishing the current job before exiting");
            let _ = signal_stop.send(true);
        }
    });

    info!(engine_version = engine::ENGINE_VERSION, "worker started");
    run(&queue, stop).await;
    info!("worker stopped");
    Ok(())
}

/// Main loop. Never interrupts a job halfway: it only stops between jobs.
async fn run<Q: JobQueue>(queue: &Q, mut stop: watch::Receiver<bool>) {
    while !*stop.borrow() {
        match process_next(queue).await {
            Ok(true) => {}
            Ok(false) => {
                tokio::select! {
                    _ = tokio::time::sleep(IDLE_WAIT) => {}
                    _ = stop.changed() => {}
                }
            }
            Err(e) => {
                error!(error = %e, code = e.code(), "failed to talk to the queue");
                tokio::time::sleep(IDLE_WAIT).await;
            }
        }
    }
}

/// Claims and runs one job. Returns `false` when the queue is empty.
async fn process_next<Q: JobQueue>(queue: &Q) -> Result<bool, QueueError> {
    let Some(job) = queue.claim().await? else {
        return Ok(false);
    };
    info!(id = job.id, kind = %job.kind, attempt = job.attempts, "job claimed");
    match tasks::execute(&job).await {
        Ok(()) => {
            queue.complete(job.id).await?;
            info!(id = job.id, "job done");
        }
        Err(e) => {
            warn!(id = job.id, error = %e, "job failed");
            queue.fail(job.id, &format!("{e:#}")).await?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use job_queue::{InMemoryJobQueue, JobKind, JobStatus, NewJob};
    use serde_json::json;

    #[tokio::test]
    async fn empty_queue_processes_nothing() {
        let queue = InMemoryJobQueue::new(1);
        assert!(!process_next(&queue).await.expect("queue responds"));
    }

    #[tokio::test]
    async fn unimplemented_job_ends_as_failed() {
        let queue = InMemoryJobQueue::new(1);
        let id = queue
            .enqueue(NewJob {
                kind: JobKind::Report,
                payload: json!({ "calculation_id": "c1" }),
            })
            .await
            .expect("enqueues");
        assert!(process_next(&queue).await.expect("processes"));
        assert!(matches!(queue.status(id).await, Some(JobStatus::Failed(_))));
    }

    #[tokio::test]
    async fn stops_when_signaled() {
        let queue = InMemoryJobQueue::new(1);
        let (signal, stop) = watch::channel(true);
        run(&queue, stop).await;
        drop(signal);
    }
}
