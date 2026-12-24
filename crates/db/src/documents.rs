use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::DbError;

/// A fiscal document ready to be stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewDocument {
    pub company_id: Uuid,
    pub access_key: String,
    /// `inbound` or `outbound`.
    pub direction: &'static str,
    /// `nfe55`, `nfce65` or `nfse_national`.
    pub doc_type: &'static str,
    /// `normal`, `complementary`, `adjustment`, `return`, `credit_note` or `debit_note`.
    pub purpose: &'static str,
    pub issued_at: DateTime<FixedOffset>,
    /// Day the operation counts for taxes.
    pub accrual_date: NaiveDate,
    /// `None` when the service provider is an individual or a company abroad.
    pub issuer_cnpj: Option<String>,
    pub issuer_crt: Option<i16>,
    pub issuer_ibs_cbs_regime: Option<i16>,
    pub recipient_tax_id: Option<String>,
    /// `cpf` or `cnpj`.
    pub recipient_kind: Option<&'static str>,
    pub total: Decimal,
    pub revenue: Decimal,
    pub icms: Decimal,
    pub iss: Decimal,
    pub cbs: Decimal,
    pub ibs: Decimal,
    pub pis: Decimal,
    pub cofins: Decimal,
    /// The invoice has the CBS and IBS totals, even if they are zero.
    pub cbs_ibs_informed: bool,
    pub simples_cbs: Decimal,
    pub simples_ibs: Decimal,
    /// Revenue of each CFOP. Empty for documents that do not use CFOPs (NFS-e).
    pub revenue_by_cfop: Vec<(String, Decimal)>,
    pub exported_service: bool,
    pub xml_key: String,
    pub xml_sha256: String,
    pub keep_until: NaiveDate,
    /// `None` for documents that did not come from an import (tests, manual entry).
    pub import_batch_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewInstallment {
    pub number: String,
    pub due_date: NaiveDate,
    pub amount: Decimal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCancellation {
    pub company_id: Uuid,
    pub access_key: String,
    pub cancelled_at: DateTime<FixedOffset>,
    pub xml_key: String,
    pub xml_sha256: String,
    pub keep_until: NaiveDate,
    pub import_batch_id: Option<Uuid>,
}

/// Inserts the document, its revenue by CFOP and its installments. Returns `false` when the document already
/// existed (same company and access key), in which case nothing is written.
///
/// A document whose cancellation arrived earlier is stored already cancelled.
pub async fn insert_document(
    conn: &mut PgConnection,
    doc: &NewDocument,
    installments: &[NewInstallment],
) -> Result<bool, DbError> {
    let issued_at: DateTime<Utc> = doc.issued_at.with_timezone(&Utc);
    let inserted = sqlx::query!(
        r#"INSERT INTO fiscal_document
             (company_id, access_key, direction, doc_type, issued_at, issuer_cnpj, issuer_crt,
              recipient_tax_id, recipient_kind, total, icms, iss, cbs, ibs,
              xml_key, xml_sha256, keep_until, import_batch_id,
              purpose, revenue, issuer_ibs_cbs_regime, simples_cbs, simples_ibs,
              pis, cofins, cbs_ibs_informed, accrual_date, exported_service, cancelled)
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                   $21, $22, $23, $24, $25, $26, $27, $28, $29, $30,
                   EXISTS (SELECT 1 FROM cancellation_event
                            WHERE company_id = $19 AND access_key = $20))
           ON CONFLICT (company_id, access_key) DO NOTHING"#,
        doc.company_id,
        doc.access_key,
        doc.direction,
        doc.doc_type,
        issued_at,
        doc.issuer_cnpj,
        doc.issuer_crt,
        doc.recipient_tax_id,
        doc.recipient_kind,
        doc.total,
        doc.icms,
        doc.iss,
        doc.cbs,
        doc.ibs,
        doc.xml_key,
        doc.xml_sha256,
        doc.keep_until,
        doc.import_batch_id,
        doc.company_id,
        doc.access_key,
        doc.purpose,
        doc.revenue,
        doc.issuer_ibs_cbs_regime,
        doc.simples_cbs,
        doc.simples_ibs,
        doc.pis,
        doc.cofins,
        doc.cbs_ibs_informed,
        doc.accrual_date,
        doc.exported_service
    )
    .execute(&mut *conn)
    .await?
    .rows_affected()
        == 1;

    if inserted {
        for (cfop, revenue) in &doc.revenue_by_cfop {
            sqlx::query!(
                "INSERT INTO fiscal_document_cfop (company_id, access_key, cfop, revenue)
                 VALUES ($1, $2, $3, $4)",
                doc.company_id,
                doc.access_key,
                cfop,
                revenue
            )
            .execute(&mut *conn)
            .await?;
        }
        for i in installments {
            sqlx::query!(
                "INSERT INTO installment (company_id, access_key, number, due_date, amount)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT DO NOTHING",
                doc.company_id,
                doc.access_key,
                i.number,
                i.due_date,
                i.amount
            )
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(inserted)
}

/// Stores the cancellation and marks the document as cancelled if it already exists.
/// Returns `false` when this cancellation had already been stored.
pub async fn insert_cancellation(
    conn: &mut PgConnection,
    c: &NewCancellation,
) -> Result<bool, DbError> {
    let cancelled_at: DateTime<Utc> = c.cancelled_at.with_timezone(&Utc);
    let inserted = sqlx::query!(
        "INSERT INTO cancellation_event
           (company_id, access_key, cancelled_at, xml_key, xml_sha256, keep_until, import_batch_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (company_id, access_key) DO NOTHING",
        c.company_id,
        c.access_key,
        cancelled_at,
        c.xml_key,
        c.xml_sha256,
        c.keep_until,
        c.import_batch_id
    )
    .execute(&mut *conn)
    .await?
    .rows_affected()
        == 1;

    sqlx::query!(
        "UPDATE fiscal_document SET cancelled = true WHERE company_id = $1 AND access_key = $2",
        c.company_id,
        c.access_key
    )
    .execute(&mut *conn)
    .await?;
    Ok(inserted)
}

/// Stored document summary, used by tests and development tooling.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredDocument {
    pub access_key: String,
    pub doc_type: String,
    pub direction: String,
    pub total: Decimal,
    pub cancelled: bool,
    pub xml_key: String,
    pub keep_until: NaiveDate,
    pub installments: i64,
}

pub async fn list_documents(
    pool: &PgPool,
    company_id: Uuid,
) -> Result<Vec<StoredDocument>, DbError> {
    Ok(sqlx::query_as!(
        StoredDocument,
        r#"SELECT d.access_key, d.doc_type, d.direction, d.total, d.cancelled, d.xml_key, d.keep_until,
                  (SELECT count(*) FROM installment i
                    WHERE i.company_id = d.company_id AND i.access_key = d.access_key) AS "installments!"
             FROM fiscal_document d
            WHERE d.company_id = $1
            ORDER BY d.issued_at, d.access_key"#,
        company_id
    )
    .fetch_all(pool)
    .await?)
}
