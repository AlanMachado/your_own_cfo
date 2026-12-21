-- Legal rules, customer classification and stored calculations (feature 2).

-- A rule set is everything the engine needs for one period of validity (RN-01):
-- CBS and IBS rates plus the Simples Nacional brackets. Global data, written only by admins.
CREATE TABLE rule_set (
    version        text        PRIMARY KEY,
    effective_from date        NOT NULL,
    effective_to   date,
    cbs_rate       numeric(9,6) NOT NULL CHECK (cbs_rate BETWEEN 0 AND 1),
    ibs_rate       numeric(9,6) NOT NULL CHECK (ibs_rate BETWEEN 0 AND 1),
    legal_source   text        NOT NULL,
    -- false until an accountant checks every number against the law.
    validated      boolean     NOT NULL DEFAULT false,
    created_at     timestamptz NOT NULL DEFAULT now(),
    CHECK (effective_to IS NULL OR effective_to >= effective_from)
);

CREATE TABLE simples_bracket (
    rule_set_version text          NOT NULL REFERENCES rule_set ON DELETE CASCADE,
    annex            text          NOT NULL CHECK (annex IN ('I', 'II', 'III', 'IV', 'V')),
    number           smallint      NOT NULL CHECK (number BETWEEN 1 AND 6),
    rbt12_limit      numeric(18,2) NOT NULL CHECK (rbt12_limit > 0),
    nominal_rate     numeric(9,6)  NOT NULL CHECK (nominal_rate BETWEEN 0 AND 1),
    deduction        numeric(18,2) NOT NULL CHECK (deduction >= 0),
    -- CBS and IBS shares of the DAS ("partilha"), the only shares Phase 1 uses.
    cbs_share        numeric(9,6)  NOT NULL CHECK (cbs_share BETWEEN 0 AND 1),
    ibs_share        numeric(9,6)  NOT NULL CHECK (ibs_share BETWEEN 0 AND 1),
    PRIMARY KEY (rule_set_version, annex, number)
);

-- Customers (CNPJ) the accountant marked by hand. Without a row, a CNPJ customer
-- counts as standard regime (RN-04).
CREATE TABLE customer_classification (
    company_id   uuid        NOT NULL REFERENCES company,
    customer_cnpj char(14)   NOT NULL,
    regime       text        NOT NULL CHECK (regime IN ('standard', 'simples')),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (company_id, customer_cnpj)
);

-- Every comparison is stored with its inputs and rule version, so it can be reproduced (RN-13).
CREATE TABLE calculation (
    id             uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
    company_id     uuid        NOT NULL REFERENCES company,
    kind           text        NOT NULL CHECK (kind IN ('comparison', 'cash')),
    period_from    date        NOT NULL,
    period_to      date        NOT NULL,
    rules_version  text        NOT NULL REFERENCES rule_set,
    rules_validated boolean    NOT NULL,
    engine_version text        NOT NULL,
    input          jsonb       NOT NULL,
    result         jsonb       NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    CHECK (period_to >= period_from)
);

CREATE INDEX calculation_company_idx ON calculation (company_id, created_at DESC);
