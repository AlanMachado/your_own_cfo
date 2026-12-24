//! `report` job: renders the PDF of a stored comparison and saves it in storage (RF-06).

use std::time::Duration;

use anyhow::{Context, anyhow};
use bytes::Bytes;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use db::PgPool;
use db::reports::ReportSource;
use engine::{Comparison, Money};
use report::{ComparisonReport, ReportDecision, ReportRules, TEMPLATE_VERSION, comparison_pdf};
use serde::{Deserialize, Serialize};
use storage::BlobStore;
use tracing::info;
use uuid::Uuid;

use super::comparison::{StoredInput, semester_of};
use crate::decision::{self, Decision};

/// Brazil has had no daylight saving time since 2019.
const BRASILIA_OFFSET_SECONDS: i32 = -3 * 3600;
/// How long a download link works.
pub const LINK_TTL: Duration = Duration::from_secs(24 * 3600);

/// Payload of a `JobKind::Report` job.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportPayload {
    pub calculation_id: Uuid,
}

#[derive(Clone, Debug)]
pub struct StoredReport {
    pub key: String,
    pub pdf: Bytes,
}

/// Calculation, decision and template version decide the content, so they name the file: a new
/// decision or layout never overwrites a report already delivered.
fn report_key(company_id: Uuid, calculation_id: Uuid, decision: Option<&Decision>) -> String {
    let decision = decision.map_or(0, |d| d.id);
    format!("reports/{company_id}/{calculation_id}-d{decision}-v{TEMPLATE_VERSION}.pdf")
}

/// The day of a timestamp in Brasília.
fn local_day(at: DateTime<Utc>) -> anyhow::Result<NaiveDate> {
    let offset = FixedOffset::east_opt(BRASILIA_OFFSET_SECONDS).ok_or(anyhow!("offset"))?;
    Ok(at.with_timezone(&offset).date_naive())
}

fn render(
    calculation_id: Uuid,
    source: ReportSource,
    decision: Option<Decision>,
) -> anyhow::Result<Vec<u8>> {
    // Older engines stored fewer fields than the report shows.
    let too_old = || {
        format!(
            "calculation {calculation_id}, made by engine {}, does not have everything the \
             report needs; run the comparison again",
            source.engine_version
        )
    };
    let input: StoredInput = serde_json::from_value(source.input).with_context(too_old)?;
    let comparison: Comparison = serde_json::from_value(source.result).with_context(too_old)?;
    let validation = match (source.validated_by.as_deref(), source.validated_on) {
        (Some(by), Some(on)) if source.rules_validated => Some((by, on)),
        _ => None,
    };
    let decision = match &decision {
        Some(d) => Some(ReportDecision {
            regime: d.regime,
            decided_by: &d.decided_by,
            decided_on: local_day(d.decided_at)?,
            reason: &d.reason,
        }),
        None => None,
    };
    let calculation_id = calculation_id.to_string();
    Ok(comparison_pdf(&ComparisonReport {
        office: &source.office_name,
        company: &source.company_name,
        cnpj: &source.company_cnpj,
        calculation_id: &calculation_id,
        engine_version: &source.engine_version,
        calculated_on: local_day(source.created_at)?,
        period: (source.period_from, source.period_to),
        semester: semester_of(input.rules_on),
        rbt12_invoices: input.rbt12_invoices,
        activity_started_on: input.activity_started_on,
        input: &input.aggregation.input,
        summary: &input.aggregation.summary,
        settings: &input.settings,
        comparison: &comparison,
        rules: ReportRules {
            version: &source.rules_version,
            legal_source: &source.legal_source,
            revenue_sublimit: source.revenue_sublimit.map(Money::new),
            validation,
        },
        decision,
    })?)
}

/// Renders and stores the report of a comparison, with the accountant's decision over it when
/// that decision is in force.
pub async fn run(
    pool: &PgPool,
    store: &BlobStore,
    calculation_id: Uuid,
) -> anyhow::Result<StoredReport> {
    let source = db::reports::comparison_source(pool, calculation_id).await?;
    let company_id = source.company_id;
    let decision = decision::history(pool, company_id)
        .await?
        .into_iter()
        .find(|d| d.in_force && d.calculation_id == calculation_id);
    let key = report_key(company_id, calculation_id, decision.as_ref());

    // Typesetting takes a good part of a second of pure CPU.
    let pdf = tokio::task::spawn_blocking(move || render(calculation_id, source, decision))
        .await
        .context("report rendering stopped")??;
    let pdf = Bytes::from(pdf);
    store.put_as(&key, pdf.clone(), "application/pdf").await?;
    info!(calculation = %calculation_id, %key, bytes = pdf.len(), "report stored");
    Ok(StoredReport { key, pdf })
}
