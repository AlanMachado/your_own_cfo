//! Main worker loop: claim a job, run it, record the outcome.

use std::time::Duration;

use engine::CalcError;
use job_queue::{JobQueue, QueueError};
use tokio::sync::watch;
use tracing::{error, info, warn};

use crate::tasks::TaskRunner;

/// Wait when the queue is empty.
pub const IDLE_WAIT: Duration = Duration::from_secs(2);

/// Runs until `stop` becomes true. Never interrupts a job halfway: it only stops between jobs.
pub async fn run<Q: JobQueue, R: TaskRunner>(
    queue: &Q,
    runner: &R,
    mut stop: watch::Receiver<bool>,
) {
    while !*stop.borrow() {
        match process_next(queue, runner).await {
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
pub async fn process_next<Q: JobQueue, R: TaskRunner>(
    queue: &Q,
    runner: &R,
) -> Result<bool, QueueError> {
    let Some(job) = queue.claim().await? else {
        return Ok(false);
    };
    info!(id = job.id, kind = %job.kind, attempt = job.attempts, "job claimed");
    match runner.execute(&job).await {
        Ok(()) => {
            queue.complete(job.id).await?;
            info!(id = job.id, "job done");
        }
        Err(e) => match e
            .downcast_ref::<CalcError>()
            .filter(|c| c.needs_manual_review())
        {
            Some(c) => {
                warn!(id = job.id, code = c.code(), "job needs manual review");
                queue.reject(job.id, &format!("{}: {c}", c.code())).await?;
            }
            None => {
                warn!(id = job.id, error = %e, "job failed");
                queue.fail(job.id, &format!("{e:#}")).await?;
            }
        },
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use engine::Money;
    use job_queue::{InMemoryJobQueue, Job, JobKind, JobStatus, NewJob};
    use rust_decimal_macros::dec;
    use serde_json::json;

    struct AlwaysOk;
    impl TaskRunner for AlwaysOk {
        async fn execute(&self, _job: &Job) -> anyhow::Result<()> {
            Ok(())
        }
    }

    struct AlwaysFails;
    impl TaskRunner for AlwaysFails {
        async fn execute(&self, _job: &Job) -> anyhow::Result<()> {
            bail!("boom")
        }
    }

    fn report_job() -> NewJob {
        NewJob {
            kind: JobKind::Report,
            payload: json!({ "calculation_id": "c1" }),
        }
    }

    #[tokio::test]
    async fn empty_queue_processes_nothing() {
        let queue = InMemoryJobQueue::new(1);
        assert!(
            !process_next(&queue, &AlwaysOk)
                .await
                .expect("queue responds")
        );
    }

    #[tokio::test]
    async fn successful_job_is_done() {
        let queue = InMemoryJobQueue::new(1);
        let id = queue.enqueue(report_job()).await.expect("enqueues");
        assert!(process_next(&queue, &AlwaysOk).await.expect("processes"));
        assert_eq!(queue.status(id).await, Some(JobStatus::Done));
    }

    #[tokio::test]
    async fn failing_job_ends_as_failed() {
        let queue = InMemoryJobQueue::new(1);
        let id = queue.enqueue(report_job()).await.expect("enqueues");
        assert!(process_next(&queue, &AlwaysFails).await.expect("processes"));
        assert_eq!(
            queue.status(id).await,
            Some(JobStatus::Failed("boom".into()))
        );
    }

    struct AboveSublimit;
    impl TaskRunner for AboveSublimit {
        async fn execute(&self, _job: &Job) -> anyhow::Result<()> {
            let error = CalcError::Rbt12AboveSublimit {
                rbt12: Money::new(dec!(4000000)),
                sublimit: Money::new(dec!(3600000)),
            };
            Err(anyhow::Error::from(error).context("comparison"))
        }
    }

    #[tokio::test]
    async fn job_for_manual_review_is_not_repeated() {
        let queue = InMemoryJobQueue::new(5);
        let id = queue.enqueue(report_job()).await.expect("enqueues");
        assert!(
            process_next(&queue, &AboveSublimit)
                .await
                .expect("processes")
        );
        let Some(JobStatus::Failed(error)) = queue.status(id).await else {
            panic!("failed on the first attempt");
        };
        assert!(error.starts_with("RBT12_ABOVE_SUBLIMIT: "), "{error}");
    }

    #[tokio::test]
    async fn stops_when_signaled() {
        let queue = InMemoryJobQueue::new(1);
        let (signal, stop) = watch::channel(true);
        run(&queue, &AlwaysOk, stop).await;
        drop(signal);
    }
}
