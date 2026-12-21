-- Worker job queue.
-- Consumed with FOR UPDATE SKIP LOCKED (crates/job-queue/src/postgres.rs).

CREATE TABLE job (
    id         bigserial   PRIMARY KEY,
    kind       text        NOT NULL CHECK (kind IN ('import', 'recalculation', 'report', 'purge')),
    payload    jsonb       NOT NULL,
    status     text        NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'done', 'failed')),
    attempts   smallint    NOT NULL DEFAULT 0,
    run_at     timestamptz NOT NULL DEFAULT now(),
    error      text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX job_ready_idx ON job (status, run_at) WHERE status = 'queued';
CREATE INDEX job_running_idx ON job (updated_at) WHERE status = 'running';
