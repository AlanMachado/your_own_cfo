-- How much of the CBS and IBS rates the law takes away for some goods and services (LC 214/2025,
-- Title IV). Which sales qualify is a setting, chosen by the accountant.
CREATE TABLE rate_reduction (
    rule_set_version text         NOT NULL REFERENCES rule_set ON DELETE CASCADE,
    kind             text         NOT NULL
        CHECK (kind IN ('regulated_professions', 'essential_items', 'zero_rated')),
    -- 0.6 = 60% less; 1 = zero rate.
    reduction        numeric(9,6) NOT NULL CHECK (reduction > 0 AND reduction <= 1),
    PRIMARY KEY (rule_set_version, kind)
);
