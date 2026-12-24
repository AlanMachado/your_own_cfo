//! PDF reports, rendered with typst from calculations that are already stored.
//!
//! Nothing is calculated here: [`view`] turns stored values into Portuguese text and the
//! template only lays it out. The same report data always gives the same bytes, so a report
//! can be generated again at any time.

mod pdf;
mod view;

use chrono::NaiveDate;
use engine::{
    AggregationSummary, Comparison, ComparisonInput, Money, ResolvedSettings, SimplesRegime,
};
use thiserror::Error;

/// Part of the file name of every report. Raise it when the template or its texts change, so
/// that a new layout never overwrites a report already delivered.
pub const TEMPLATE_VERSION: u32 = 4;

#[derive(Debug, Error)]
pub enum ReportError {
    #[error("cannot prepare the report data: {0}")]
    Data(#[from] serde_json::Error),

    /// The template or its fonts are broken: a defect of this crate, not of the data.
    #[error("cannot render the report: {0}")]
    Render(String),
}

impl ReportError {
    /// Stable code, used in logs and API responses.
    pub fn code(&self) -> &'static str {
        match self {
            ReportError::Data(_) => "REPORT_DATA",
            ReportError::Render(_) => "REPORT_RENDER",
        }
    }
}

/// The legal rules behind the calculation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportRules<'a> {
    pub version: &'a str,
    pub legal_source: &'a str,
    pub revenue_sublimit: Option<Money>,
    /// Who validated them and when. `None` when they were not validated at calculation time.
    pub validation: Option<(&'a str, NaiveDate)>,
}

/// The accountant's decision over the calculation, when there is one in force (RN-16).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportDecision<'a> {
    pub regime: SimplesRegime,
    pub decided_by: &'a str,
    pub decided_on: NaiveDate,
    pub reason: &'a str,
}

/// Everything the comparison report shows.
#[derive(Clone, Debug)]
pub struct ComparisonReport<'a> {
    pub office: &'a str,
    pub company: &'a str,
    pub cnpj: &'a str,
    pub calculation_id: &'a str,
    pub engine_version: &'a str,
    pub calculated_on: NaiveDate,
    /// First and last day of the invoices.
    pub period: (NaiveDate, NaiveDate),
    /// First and last day of the semester the option is for.
    pub semester: (NaiveDate, NaiveDate),
    /// Invoices behind an RBT12 that came from them.
    pub rbt12_invoices: Option<u32>,
    /// Day the company was opened, when the accountant informed it.
    pub activity_started_on: Option<NaiveDate>,
    pub input: &'a ComparisonInput,
    pub summary: &'a AggregationSummary,
    pub settings: &'a ResolvedSettings,
    pub comparison: &'a Comparison,
    pub rules: ReportRules<'a>,
    pub decision: Option<ReportDecision<'a>>,
}

/// Renders the comparison report as a PDF.
pub fn comparison_pdf(report: &ComparisonReport<'_>) -> Result<Vec<u8>, ReportError> {
    let data = serde_json::to_vec(&view::View::new(report))?;
    pdf::render(include_str!("../templates/comparison.typ"), data)
}
