//! Import job: turns an uploaded ZIP of XMLs into stored invoices.
//! Flow described in "Fluxos principais → Importação de XMLs" of the technical analysis.

use std::io::Write;

use anyhow::Context;
use bytes::Bytes;
use db::PgPool;
use db::documents::{NewCancellation, NewDocument, NewInstallment};
use db::imports::{BatchCounters, BatchStatus, FileError};
use db::{PgConnection, companies::Company};
use flate2::Compression;
use flate2::write::GzEncoder;
use nfe_parser::{DocumentType, ParsedFile, Purpose, TaxId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use storage::BlobStore;
use tracing::info;
use uuid::Uuid;

use crate::retention::keep_until;
use crate::safe_zip::{Next, SafeZip, ZipLimits, ZipRejected};

/// Files processed per database transaction.
const CHUNK: usize = 100;
/// Errors kept in the batch summary; the counter still counts all of them.
const MAX_STORED_ERRORS: usize = 1_000;

/// Payload of a `JobKind::Import` job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportPayload {
    pub import_batch_id: Uuid,
}

/// Storage key of an original XML. Named after its content, so the same file is stored once.
pub fn xml_key(company_id: Uuid, sha256: &str) -> String {
    format!("xml/{company_id}/{sha256}.xml.gz")
}

/// Runs an import batch end to end.
///
/// Returns `Err` only for transient failures (database, storage), so the job is retried.
/// Problems with the ZIP itself end the batch as `failed` and return `Ok`: retrying
/// would not help. Re-running a batch is safe: every write is idempotent.
pub async fn run(
    pool: &PgPool,
    store: &BlobStore,
    batch_id: Uuid,
    limits: ZipLimits,
) -> anyhow::Result<BatchCounters> {
    let batch = db::imports::get_batch(pool, batch_id).await?;
    let company = db::companies::get_company(pool, batch.company_id).await?;
    db::imports::start_batch(pool, batch_id).await?;
    let mut counters = BatchCounters::default();

    let Some(size) = store.size(&batch.file_key).await? else {
        record_error(
            &mut counters,
            "",
            "FILE_NOT_FOUND",
            "uploaded ZIP not found",
        );
        return finish(pool, batch_id, BatchStatus::Failed, counters).await;
    };
    if size > limits.max_zip_bytes {
        let rejected = ZipRejected::TooLarge(size);
        record_error(&mut counters, "", rejected.code(), &rejected.message());
        return finish(pool, batch_id, BatchStatus::Failed, counters).await;
    }

    let bytes = store.get(&batch.file_key).await?;
    let mut zip = match SafeZip::open(bytes, limits) {
        Ok(zip) => zip,
        Err(rejected) => {
            record_error(&mut counters, "", rejected.code(), &rejected.message());
            return finish(pool, batch_id, BatchStatus::Failed, counters).await;
        }
    };

    let mut tx = pool.begin().await?;
    let mut in_chunk = 0;
    let mut status = BatchStatus::Done;
    while let Some(next) = zip.next_entry() {
        match next {
            Next::Item(item) => {
                counters.total += 1;
                process_file(
                    &mut tx,
                    store,
                    &company,
                    batch_id,
                    &item.name,
                    item.data,
                    &mut counters,
                )
                .await?;
            }
            Next::FileError {
                name,
                code,
                message,
            } => {
                counters.total += 1;
                record_error(&mut counters, &name, code, &message);
            }
            Next::Rejected(rejected) => {
                record_error(&mut counters, "", rejected.code(), &rejected.message());
                status = BatchStatus::Failed;
                break;
            }
        }
        in_chunk += 1;
        if in_chunk == CHUNK {
            db::imports::save_progress(&mut tx, batch_id, &counters).await?;
            tx.commit().await?;
            tx = pool.begin().await?;
            in_chunk = 0;
        }
    }
    db::imports::save_progress(&mut tx, batch_id, &counters).await?;
    tx.commit().await?;

    info!(
        batch = %batch_id,
        total = counters.total,
        new = counters.new_documents,
        duplicated = counters.duplicated,
        failed = counters.failed,
        "import finished"
    );
    finish(pool, batch_id, status, counters).await
}

async fn finish(
    pool: &PgPool,
    batch_id: Uuid,
    status: BatchStatus,
    counters: BatchCounters,
) -> anyhow::Result<BatchCounters> {
    db::imports::finish_batch(pool, batch_id, status, &counters).await?;
    Ok(counters)
}

fn record_error(counters: &mut BatchCounters, file: &str, code: &str, message: &str) {
    counters.failed += 1;
    if counters.errors.len() < MAX_STORED_ERRORS {
        counters.errors.push(FileError {
            file: file.to_owned(),
            code: code.to_owned(),
            message: message.to_owned(),
        });
    }
}

/// True when the content looks like XML (first non-blank character is `<`, after an optional BOM).
fn looks_like_xml(data: &[u8]) -> bool {
    let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    data.iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|b| *b == b'<')
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn gzip(data: &[u8]) -> anyhow::Result<Bytes> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    Ok(Bytes::from(encoder.finish()?))
}

async fn process_file(
    conn: &mut PgConnection,
    store: &BlobStore,
    company: &Company,
    batch_id: Uuid,
    name: &str,
    data: Vec<u8>,
    counters: &mut BatchCounters,
) -> anyhow::Result<()> {
    if !looks_like_xml(&data) {
        // PDFs (DANFE), spreadsheets and other attachments are common in accountants' ZIPs.
        counters.ignored += 1;
        return Ok(());
    }

    let parsed = match nfe_parser::parse(&data) {
        Ok(parsed) => parsed,
        Err(e) => {
            record_error(counters, name, e.code(), &e.to_string());
            return Ok(());
        }
    };
    let sha = sha256_hex(&data);
    let key = xml_key(company.id, &sha);

    match parsed {
        ParsedFile::Document(doc) => {
            let Some(direction) = nfe_parser::direction(&doc, company.cnpj.trim()) else {
                counters.other_cnpj += 1;
                return Ok(());
            };
            store
                .put(&key, gzip(&data)?)
                .await
                .with_context(|| format!("store {name}"))?;

            let (recipient_tax_id, recipient_kind) = match &doc.recipient {
                Some(TaxId::Cnpj(v)) => (Some(v.clone()), Some("cnpj")),
                Some(TaxId::Cpf(v)) => (Some(v.clone()), Some("cpf")),
                None => (None, None),
            };
            let new = NewDocument {
                company_id: company.id,
                access_key: doc.access_key.clone(),
                direction: match direction {
                    nfe_parser::Direction::Inbound => "inbound",
                    nfe_parser::Direction::Outbound => "outbound",
                },
                doc_type: match doc.doc_type {
                    DocumentType::Nfe55 => "nfe55",
                    DocumentType::Nfce65 => "nfce65",
                    DocumentType::NfseNational => "nfse_national",
                },
                purpose: match doc.purpose {
                    Purpose::Normal => "normal",
                    Purpose::Complementary => "complementary",
                    Purpose::Adjustment => "adjustment",
                    Purpose::Return => "return",
                    Purpose::CreditNote => "credit_note",
                    Purpose::DebitNote => "debit_note",
                },
                issued_at: doc.issued_at,
                accrual_date: doc.accrual_date,
                issuer_cnpj: doc.issuer_cnpj.clone(),
                issuer_crt: doc.issuer_crt.map(i16::from),
                issuer_ibs_cbs_regime: doc.ibs_cbs_regime.map(i16::from),
                recipient_tax_id,
                recipient_kind,
                total: doc.total.value(),
                revenue: doc.revenue.value(),
                icms: doc.icms.value(),
                iss: doc.iss.value(),
                cbs: doc.cbs.value(),
                ibs: doc.ibs.value(),
                simples_cbs: doc.simples_cbs.value(),
                simples_ibs: doc.simples_ibs.value(),
                pis: doc.pis.value(),
                cofins: doc.cofins.value(),
                cbs_ibs_informed: doc.cbs_ibs_informed,
                revenue_by_cfop: doc
                    .revenue_by_cfop
                    .iter()
                    .map(|(cfop, revenue)| (cfop.clone(), revenue.value()))
                    .collect(),
                exported_service: doc.exported_service,
                xml_key: key.clone(),
                xml_sha256: sha.clone(),
                keep_until: keep_until(doc.issued_at.date_naive()),
                import_batch_id: Some(batch_id),
            };
            let installments: Vec<NewInstallment> = doc
                .installments
                .iter()
                .map(|i| NewInstallment {
                    number: i.number.clone(),
                    due_date: i.due_date,
                    amount: i.amount.value(),
                })
                .collect();

            if db::documents::insert_document(conn, &new, &installments).await? {
                counters.new_documents += 1;
            } else {
                counters.duplicated += 1;
            }
            // The cancellation event of the replaced invoice may not be in the ZIP. Without it,
            // the same service would count twice.
            if let Some(replaced) = &doc.replaces {
                let cancellation = NewCancellation {
                    company_id: company.id,
                    access_key: replaced.clone(),
                    cancelled_at: doc.issued_at,
                    xml_key: key,
                    xml_sha256: sha,
                    keep_until: keep_until(doc.issued_at.date_naive()),
                    import_batch_id: Some(batch_id),
                };
                db::documents::insert_cancellation(conn, &cancellation).await?;
            }
        }
        ParsedFile::Cancellation(event) => {
            store
                .put(&key, gzip(&data)?)
                .await
                .with_context(|| format!("store {name}"))?;
            let new = NewCancellation {
                company_id: company.id,
                access_key: event.access_key,
                cancelled_at: event.at,
                xml_key: key,
                xml_sha256: sha,
                keep_until: keep_until(event.at.date_naive()),
                import_batch_id: Some(batch_id),
            };
            if db::documents::insert_cancellation(conn, &new).await? {
                counters.cancellations += 1;
            } else {
                counters.duplicated += 1;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_xml_content() {
        assert!(looks_like_xml(b"<?xml version=\"1.0\"?><a/>"));
        assert!(looks_like_xml(b"\xEF\xBB\xBF  \n<nfeProc/>"));
        assert!(!looks_like_xml(b"%PDF-1.7"));
        assert!(!looks_like_xml(b""));
    }

    #[test]
    fn xml_key_is_content_addressed() {
        let company = Uuid::nil();
        let sha = sha256_hex(b"<a/>");
        assert_eq!(sha.len(), 64);
        assert_eq!(
            xml_key(company, &sha),
            format!("xml/{company}/{sha}.xml.gz")
        );
    }

    #[test]
    fn errors_are_capped_but_counted() {
        let mut counters = BatchCounters::default();
        for i in 0..(MAX_STORED_ERRORS + 5) {
            record_error(&mut counters, &format!("f{i}.xml"), "INVALID_XML", "bad");
        }
        assert_eq!(counters.failed as usize, MAX_STORED_ERRORS + 5);
        assert_eq!(counters.errors.len(), MAX_STORED_ERRORS);
    }
}
