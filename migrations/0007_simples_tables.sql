-- Full Simples Nacional tables: ISS cap, revenue sublimit, who validated a rule set, and
-- replacing one rule set with another.

ALTER TABLE rule_set
    -- Above it, ICMS, ISS and IBS are paid outside the DAS.
    ADD COLUMN revenue_sublimit numeric(18,2) CHECK (revenue_sublimit > 0),
    -- The accountant who checked every number, and when. A validated set never changes again.
    ADD COLUMN validated_by text CHECK (btrim(validated_by) <> ''),
    ADD COLUMN validated_on date,
    -- A replaced set is out of force, but stays because old calculations point to it.
    ADD COLUMN replaced_by text REFERENCES rule_set,
    ADD CHECK (replaced_by <> version),
    ADD CHECK (NOT validated OR (validated_by IS NOT NULL AND validated_on IS NOT NULL));

-- Cap on the ISS inside the DAS: when the effective rate is above `iss_cap_above`, the ISS is
-- `iss_cap_rate` and CBS and IBS take these shares of the rest of the effective rate.
ALTER TABLE simples_bracket
    ADD COLUMN iss_cap_above     numeric(9,7) CHECK (iss_cap_above BETWEEN 0 AND 1),
    ADD COLUMN iss_cap_rate      numeric(9,6) CHECK (iss_cap_rate BETWEEN 0 AND 1),
    ADD COLUMN iss_cap_cbs_share numeric(9,6) CHECK (iss_cap_cbs_share BETWEEN 0 AND 1),
    ADD COLUMN iss_cap_ibs_share numeric(9,6) CHECK (iss_cap_ibs_share BETWEEN 0 AND 1),
    ADD CHECK (
        num_nonnulls(iss_cap_above, iss_cap_rate, iss_cap_cbs_share, iss_cap_ibs_share) IN (0, 4)
    );
