use std::collections::BTreeMap;

use tokio::sync::Mutex;

use crate::{Job, JobQueue, NewJob, QueueError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Done,
    Failed(String),
}

#[derive(Debug)]
struct Entry {
    job: Job,
    status: JobStatus,
}

/// In-memory queue for tests. Same semantics as the Postgres one, without the retry delay.
#[derive(Debug)]
pub struct InMemoryJobQueue {
    max_attempts: i16,
    jobs: Mutex<BTreeMap<i64, Entry>>,
}

impl InMemoryJobQueue {
    pub fn new(max_attempts: i16) -> Self {
        InMemoryJobQueue {
            max_attempts,
            jobs: Mutex::new(BTreeMap::new()),
        }
    }

    pub async fn status(&self, id: i64) -> Option<JobStatus> {
        self.jobs.lock().await.get(&id).map(|e| e.status.clone())
    }
}

impl JobQueue for InMemoryJobQueue {
    async fn enqueue(&self, new: NewJob) -> Result<i64, QueueError> {
        let mut jobs = self.jobs.lock().await;
        let id = jobs.keys().next_back().map_or(1, |last| last + 1);
        jobs.insert(
            id,
            Entry {
                job: Job {
                    id,
                    kind: new.kind,
                    payload: new.payload,
                    attempts: 0,
                },
                status: JobStatus::Queued,
            },
        );
        Ok(id)
    }

    async fn claim(&self) -> Result<Option<Job>, QueueError> {
        let mut jobs = self.jobs.lock().await;
        let Some(entry) = jobs.values_mut().find(|e| e.status == JobStatus::Queued) else {
            return Ok(None);
        };
        entry.status = JobStatus::Running;
        entry.job.attempts += 1;
        Ok(Some(entry.job.clone()))
    }

    async fn complete(&self, id: i64) -> Result<(), QueueError> {
        if let Some(e) = self.jobs.lock().await.get_mut(&id) {
            e.status = JobStatus::Done;
        }
        Ok(())
    }

    async fn fail(&self, id: i64, error: &str) -> Result<(), QueueError> {
        if let Some(e) = self.jobs.lock().await.get_mut(&id) {
            e.status = if e.job.attempts >= self.max_attempts {
                JobStatus::Failed(error.to_owned())
            } else {
                JobStatus::Queued
            };
        }
        Ok(())
    }

    async fn reject(&self, id: i64, error: &str) -> Result<(), QueueError> {
        if let Some(e) = self.jobs.lock().await.get_mut(&id) {
            e.status = JobStatus::Failed(error.to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JobKind;
    use serde_json::json;

    fn new_job() -> NewJob {
        NewJob {
            kind: JobKind::Recalculation,
            payload: json!({ "company_id": "c1" }),
        }
    }

    #[tokio::test]
    async fn claims_completes_and_empties() {
        let queue = InMemoryJobQueue::new(3);
        let id = queue.enqueue(new_job()).await.expect("enqueues");
        let job = queue.claim().await.expect("claims").expect("has a job");
        assert_eq!(job.id, id);
        assert_eq!(job.attempts, 1);
        assert!(queue.claim().await.expect("claims").is_none());
        queue.complete(id).await.expect("completes");
        assert_eq!(queue.status(id).await, Some(JobStatus::Done));
    }

    #[tokio::test]
    async fn failure_requeues_until_the_limit() {
        let queue = InMemoryJobQueue::new(2);
        let id = queue.enqueue(new_job()).await.expect("enqueues");

        queue.claim().await.expect("claims");
        queue.fail(id, "first").await.expect("fails");
        assert_eq!(queue.status(id).await, Some(JobStatus::Queued));

        let job = queue.claim().await.expect("claims").expect("has a job");
        assert_eq!(job.attempts, 2);
        queue.fail(id, "second").await.expect("fails");
        assert_eq!(
            queue.status(id).await,
            Some(JobStatus::Failed("second".into()))
        );
    }

    #[test]
    fn kind_round_trips_as_text() {
        for kind in [
            JobKind::Import,
            JobKind::Recalculation,
            JobKind::Report,
            JobKind::Purge,
        ] {
            assert_eq!(kind.as_str().parse::<JobKind>().ok(), Some(kind));
        }
        assert!("other".parse::<JobKind>().is_err());
    }
}
