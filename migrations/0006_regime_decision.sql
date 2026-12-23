-- The regime the accountant finally chose for a company in a semester (RN-16).

ALTER TABLE calculation ADD CONSTRAINT calculation_id_company_key UNIQUE (id, company_id);

-- Append-only. The decision in force for a semester is its latest row; earlier rows are the
-- history. What the system recommended is not copied: it stays in the linked calculation.
CREATE TABLE regime_decision (
    id             bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    company_id     uuid        NOT NULL REFERENCES company,
    -- The option is made per semester: January 1st or July 1st.
    semester_start date        NOT NULL CHECK (
        extract(day FROM semester_start) = 1 AND extract(month FROM semester_start) IN (1, 7)
    ),
    -- The comparison the accountant was looking at.
    calculation_id uuid        NOT NULL,
    regime         text        NOT NULL CHECK (regime IN ('pure', 'hybrid')),
    -- Free text until authentication exists; then it becomes a reference to the user.
    decided_by     text        NOT NULL CHECK (btrim(decided_by) <> ''),
    reason         text        NOT NULL CHECK (btrim(reason) <> ''),
    created_at     timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (calculation_id, company_id) REFERENCES calculation (id, company_id)
);

CREATE INDEX regime_decision_semester_idx
    ON regime_decision (company_id, semester_start, id DESC);
