-- What the accountant decides: one default per office, exceptions per company, full history.

-- Append-only. The current settings of an office (company_id is null) or of a company are its
-- latest row; earlier rows are the history. A row holds only what was chosen at that level:
-- a missing key inherits from the level above. The format is engine::SettingsOverride.
ALTER TABLE company ADD CONSTRAINT company_id_office_key UNIQUE (id, office_id);

CREATE TABLE settings_change (
    id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    office_id   uuid        NOT NULL REFERENCES office,
    company_id  uuid,
    settings    jsonb       NOT NULL CHECK (jsonb_typeof(settings) = 'object'),
    -- Free text until authentication exists; then it becomes a reference to the user.
    changed_by  text        NOT NULL CHECK (btrim(changed_by) <> ''),
    reason      text        NOT NULL CHECK (btrim(reason) <> ''),
    created_at  timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (company_id, office_id) REFERENCES company (id, office_id)
);

CREATE INDEX settings_change_scope_idx ON settings_change (office_id, company_id, id DESC);

-- A test rule set only says which CBS and IBS rates were shown on invoices without being
-- collected (2026). It has no brackets and cannot be used to compare regimes.
ALTER TABLE rule_set ADD COLUMN test_rates boolean NOT NULL DEFAULT false;

-- ICMS (annexes I and II) or ISS (III to V) share of the DAS.
ALTER TABLE simples_bracket
    ADD COLUMN icms_iss_share numeric(9,6) CHECK (icms_iss_share BETWEEN 0 AND 1);

-- Needed to estimate the credit of invoices that do not mention CBS and IBS.
ALTER TABLE fiscal_document
    ADD COLUMN pis numeric(18,2) NOT NULL DEFAULT 0,
    ADD COLUMN cofins numeric(18,2) NOT NULL DEFAULT 0,
    ADD COLUMN cbs_ibs_informed boolean NOT NULL DEFAULT false;

UPDATE fiscal_document SET cbs_ibs_informed = true WHERE cbs <> 0 OR ibs <> 0;

-- Revenue of each document split by CFOP, for the setting that says which ones are sales.
CREATE TABLE fiscal_document_cfop (
    company_id  uuid          NOT NULL,
    access_key  varchar(50)   NOT NULL,
    cfop        text          NOT NULL,
    revenue     numeric(18,2) NOT NULL,
    PRIMARY KEY (company_id, access_key, cfop),
    FOREIGN KEY (company_id, access_key) REFERENCES fiscal_document ON DELETE CASCADE
);

-- Documents with a single CFOP can be split exactly. The others need a new import; until
-- then they count in full and the comparison reports them.
INSERT INTO fiscal_document_cfop (company_id, access_key, cfop, revenue)
SELECT company_id, access_key, cfops[1], revenue
  FROM fiscal_document
 WHERE cardinality(cfops) = 1;

ALTER TABLE fiscal_document DROP COLUMN cfops;
