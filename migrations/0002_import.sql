-- Tables used by XML import (feature 1).
-- Row Level Security policies come with the authentication feature.

CREATE TABLE office (
    id         uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text        NOT NULL,
    cnpj       char(14)    UNIQUE,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE company (
    id               uuid         PRIMARY KEY DEFAULT gen_random_uuid(),
    office_id        uuid         NOT NULL REFERENCES office,
    cnpj             char(14)     NOT NULL,
    legal_name       text         NOT NULL,
    annex            text         NOT NULL CHECK (annex IN ('I', 'II', 'III', 'IV', 'V')),
    rbt12            numeric(18,2),
    rbt12_source     text         CHECK (rbt12_source IN ('entered', 'computed')),
    reserve_months   smallint     NOT NULL DEFAULT 2,
    profit_fraction  numeric(9,6) NOT NULL DEFAULT 0,
    default_due_days smallint     NOT NULL DEFAULT 30,
    created_at       timestamptz  NOT NULL DEFAULT now(),
    UNIQUE (office_id, cnpj)
);

CREATE TABLE import_batch (
    id            uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
    company_id    uuid        NOT NULL REFERENCES company,
    file_key      text        NOT NULL,
    status        text        NOT NULL DEFAULT 'pending'
                              CHECK (status IN ('pending', 'running', 'done', 'failed')),
    total         int         NOT NULL DEFAULT 0,
    new_documents int         NOT NULL DEFAULT 0,
    duplicated    int         NOT NULL DEFAULT 0,
    cancellations int         NOT NULL DEFAULT 0,
    other_cnpj    int         NOT NULL DEFAULT 0,
    ignored       int         NOT NULL DEFAULT 0,
    failed        int         NOT NULL DEFAULT 0,
    errors        jsonb       NOT NULL DEFAULT '[]',
    created_at    timestamptz NOT NULL DEFAULT now(),
    finished_at   timestamptz
);

CREATE TABLE fiscal_document (
    company_id       uuid          NOT NULL REFERENCES company,
    access_key       varchar(50)   NOT NULL,
    direction        text          NOT NULL CHECK (direction IN ('inbound', 'outbound')),
    doc_type         text          NOT NULL CHECK (doc_type IN ('nfe55', 'nfce65', 'nfse_national')),
    issued_at        timestamptz   NOT NULL,
    issuer_cnpj      char(14)      NOT NULL,
    issuer_crt       smallint,
    recipient_tax_id varchar(14),
    recipient_kind   text          CHECK (recipient_kind IN ('cpf', 'cnpj')),
    total            numeric(18,2) NOT NULL,
    icms             numeric(18,2) NOT NULL DEFAULT 0,
    iss              numeric(18,2) NOT NULL DEFAULT 0,
    cbs              numeric(18,2) NOT NULL DEFAULT 0,
    ibs              numeric(18,2) NOT NULL DEFAULT 0,
    cancelled        boolean       NOT NULL DEFAULT false,
    xml_key          text          NOT NULL,
    xml_sha256       char(64)      NOT NULL,
    keep_until       date          NOT NULL,
    import_batch_id  uuid          REFERENCES import_batch,
    created_at       timestamptz   NOT NULL DEFAULT now(),
    PRIMARY KEY (company_id, access_key)
);

CREATE INDEX fiscal_document_issued_idx ON fiscal_document (company_id, issued_at);
CREATE INDEX fiscal_document_recipient_idx ON fiscal_document (company_id, recipient_tax_id);

CREATE TABLE installment (
    company_id uuid          NOT NULL,
    access_key varchar(50)   NOT NULL,
    number     text          NOT NULL,
    due_date   date          NOT NULL,
    amount     numeric(18,2) NOT NULL,
    PRIMARY KEY (company_id, access_key, number),
    FOREIGN KEY (company_id, access_key) REFERENCES fiscal_document ON DELETE CASCADE
);

CREATE INDEX installment_due_idx ON installment (company_id, due_date);

-- Cancellations may arrive before the invoice they cancel, so they are stored on their own.
CREATE TABLE cancellation_event (
    company_id      uuid        NOT NULL REFERENCES company,
    access_key      varchar(50) NOT NULL,
    cancelled_at    timestamptz NOT NULL,
    xml_key         text        NOT NULL,
    xml_sha256      char(64)    NOT NULL,
    keep_until      date        NOT NULL,
    import_batch_id uuid        REFERENCES import_batch,
    created_at      timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (company_id, access_key)
);
