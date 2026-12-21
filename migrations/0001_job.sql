-- Fila de tarefas do worker.
-- Consumida com FOR UPDATE SKIP LOCKED (crates/fila/src/postgres.rs).

CREATE TABLE job (
    id            bigserial   PRIMARY KEY,
    tipo          text        NOT NULL CHECK (tipo IN ('importacao', 'recalculo', 'relatorio', 'expurgo')),
    payload       jsonb       NOT NULL,
    status        text        NOT NULL DEFAULT 'na_fila' CHECK (status IN ('na_fila', 'rodando', 'ok', 'erro')),
    tentativas    smallint    NOT NULL DEFAULT 0,
    executar_em   timestamptz NOT NULL DEFAULT now(),
    erro          text,
    criado_em     timestamptz NOT NULL DEFAULT now(),
    atualizado_em timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX job_pronto_idx ON job (status, executar_em) WHERE status = 'na_fila';
CREATE INDEX job_rodando_idx ON job (atualizado_em) WHERE status = 'rodando';
