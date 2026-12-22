-- Fields the comparison needs to tell sales from returns and to find each purchase's credit.
--
-- Documents imported before this migration keep neutral defaults (normal purpose, revenue
-- equal to the total, no Simples credit). Import them again into an empty database to get
-- the real values: import skips documents that already exist.
ALTER TABLE fiscal_document
    -- finNFe: why the invoice was issued.
    ADD COLUMN purpose text NOT NULL DEFAULT 'normal'
        CHECK (purpose IN ('normal', 'complementary', 'adjustment', 'return', 'credit_note', 'debit_note')),
    -- Products + services + freight + insurance + other charges - discounts.
    ADD COLUMN revenue numeric(18,2),
    -- tpRegimeIBSCBS: 1 = Simples paying IBS and CBS under the standard regime.
    ADD COLUMN issuer_ibs_cbs_regime smallint,
    -- CBS and IBS a Simples issuer pays inside the DAS (gTribSN).
    ADD COLUMN simples_cbs numeric(18,2) NOT NULL DEFAULT 0,
    ADD COLUMN simples_ibs numeric(18,2) NOT NULL DEFAULT 0,
    -- Distinct CFOPs of the items. Stored for the sales filter, not used yet.
    ADD COLUMN cfops text[] NOT NULL DEFAULT '{}';

UPDATE fiscal_document SET revenue = total;
ALTER TABLE fiscal_document ALTER COLUMN revenue SET NOT NULL;
