-- What the national NFS-e (service invoice) needs that the NF-e does not.

ALTER TABLE fiscal_document
    -- Day the operation counts for taxes ("competencia"). A service invoice is often issued in
    -- the month after the service.
    ADD COLUMN accrual_date date,
    -- A service sold abroad. Goods show it in the CFOP instead.
    ADD COLUMN exported_service boolean NOT NULL DEFAULT false,
    -- Null when the service provider is an individual or a company abroad.
    ALTER COLUMN issuer_cnpj DROP NOT NULL;

UPDATE fiscal_document SET accrual_date = (issued_at AT TIME ZONE 'America/Sao_Paulo')::date;
ALTER TABLE fiscal_document ALTER COLUMN accrual_date SET NOT NULL;

-- Periods are looked up by accrual date.
CREATE INDEX fiscal_document_accrual_idx ON fiscal_document (company_id, accrual_date);
DROP INDEX fiscal_document_issued_idx;
