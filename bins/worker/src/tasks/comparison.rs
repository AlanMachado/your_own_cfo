//! Recalculation job: compares the pure and hybrid regimes from a period's invoices and
//! stores the result with its inputs and rule version (RN-13).

use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroU32;

use anyhow::{Context, anyhow, bail};
use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate, Utc};
use db::PgPool;
use db::rules::{RuleSet, TestRates};
use engine::{
    Aggregation, Annex, Apportionment, Buyer, CbsIbsRates, CompanyProfile, Comparison, Fraction,
    IssCap, Money, Period, PeriodInvoices, PeriodLength, Purchase, RateReduction, Rbt12Source,
    ResolvedSettings, Rules, Sale, SaleCfops, SimplesBracket, TaxRate, YearMonth, aggregate,
    compare,
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use uuid::Uuid;

use crate::settings;

/// Brazil has had no daylight saving time since 2019; every period boundary is local midnight.
pub(crate) const BRASILIA_OFFSET_SECONDS: i32 = -3 * 3600;

/// Payload of a `JobKind::Recalculation` job. Both dates are inclusive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecalculationPayload {
    pub company_id: Uuid,
    pub period_from: NaiveDate,
    pub period_to: NaiveDate,
    /// Date whose rules apply, when it is not the period's: the day the option takes effect,
    /// to decide a coming semester from past invoices. `None` = the first day of the period.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules_on: Option<NaiveDate>,
}

/// What is stored in `calculation.input`: everything needed to redo the calculation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredInput {
    pub period_from: NaiveDate,
    pub period_to: NaiveDate,
    /// Date whose rules were applied.
    pub rules_on: NaiveDate,
    pub rbt12_source: Rbt12Source,
    /// Invoices behind an RBT12 that came from them.
    pub rbt12_invoices: Option<u32>,
    /// Day the company was opened, when the accountant informed it.
    #[serde(default)]
    pub activity_started_on: Option<NaiveDate>,
    /// The accountant's settings when the calculation ran, and where each one came from.
    /// Changing them later does not affect this calculation.
    pub settings: ResolvedSettings,
    pub aggregation: Aggregation,
}

#[derive(Clone, Debug)]
pub struct ComparisonOutcome {
    pub calculation_id: Uuid,
    pub rules_version: String,
    pub rules_validated: bool,
    pub input: StoredInput,
    pub comparison: Comparison,
}

/// Midnight in Brasília at the start of `date`.
pub fn day_start(date: NaiveDate) -> anyhow::Result<DateTime<FixedOffset>> {
    let offset = FixedOffset::east_opt(BRASILIA_OFFSET_SECONDS).ok_or(anyhow!("offset"))?;
    date.and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(offset).single())
        .ok_or_else(|| anyhow!("invalid date {date}"))
}

/// `[from, to + 1 day)` in Brasília time.
fn period_bounds(
    from: NaiveDate,
    to: NaiveDate,
) -> anyhow::Result<(DateTime<FixedOffset>, DateTime<FixedOffset>)> {
    let next = to.succ_opt().ok_or_else(|| anyhow!("invalid date {to}"))?;
    Ok((day_start(from)?, day_start(next)?))
}

/// First and last day of the 12 months that make up the RBT12 of the period's first month.
///
/// From 2027 on they end one month earlier: the 12 months before the month that precedes
/// the assessment month (LC 123, art. 18, § 1; CGSN Resolution 190/2026). For March 2027,
/// February 2026 to January 2027.
fn rbt12_window(period_from: NaiveDate) -> anyhow::Result<(NaiveDate, NaiveDate)> {
    let gap = if period_from.year() >= 2027 { 1 } else { 0 };
    let window = || {
        let month = period_from.with_day(1)?;
        let end = month.checked_sub_months(Months::new(gap))?;
        Some((end.checked_sub_months(Months::new(12))?, end.pred_opt()?))
    };
    window().ok_or_else(|| anyhow!("invalid date {period_from}"))
}

/// The 12 months that end with the period: the best estimate of the RBT12 when past invoices
/// are used to decide a later semester, whose own window is not complete yet.
fn projected_rbt12_window(period_to: NaiveDate) -> anyhow::Result<(NaiveDate, NaiveDate)> {
    let window = || {
        let start = period_to.succ_opt()?.checked_sub_months(Months::new(12))?;
        Some((start, period_to))
    };
    window().ok_or_else(|| anyhow!("invalid date {period_to}"))
}

/// Which revenue makes up an RBT12 that comes from the invoices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rbt12Basis {
    /// The sum of twelve months.
    TwelveMonths(NaiveDate, NaiveDate),
    /// Start of activity: the average month since the company was opened, times 12.
    SinceStart(NaiveDate, NaiveDate),
    /// The first two months of activity have no average yet.
    FirstBracket,
}

/// Chooses the RBT12 basis (RN-02).
///
/// `projected`: past invoices decide a later semester, whose own window is not complete.
/// Otherwise the window is the one of the period's first month. While the company is in its
/// first 13 months, it is the one of the period's last month, because the first ones have
/// little or no history (LC 123, art. 18, § 2; CGSN Resolution 190/2026: 1st bracket in the
/// 1st and 2nd months, and the average from the 3rd to the 13th).
fn rbt12_basis(
    period_from: NaiveDate,
    period_to: NaiveDate,
    projected: bool,
    activity_start: Option<NaiveDate>,
) -> anyhow::Result<Rbt12Basis> {
    // The month of opening counts as a whole month, whatever the day.
    let first_month = match activity_start {
        Some(day) => Some(first_day_of_month(day)?),
        None => None,
    };
    let started_after = |day: NaiveDate| first_month.is_some_and(|first| first > day);

    let mut window = if projected {
        projected_rbt12_window(period_to)?
    } else {
        rbt12_window(period_from)?
    };
    if !projected && started_after(window.0) {
        window = rbt12_window(period_to)?;
    }
    let (from, to) = window;
    Ok(match first_month {
        Some(_) if started_after(to) => Rbt12Basis::FirstBracket,
        Some(first) if first > from => Rbt12Basis::SinceStart(first, to),
        _ => Rbt12Basis::TwelveMonths(from, to),
    })
}

fn first_day_of_month(date: NaiveDate) -> anyhow::Result<NaiveDate> {
    date.with_day(1)
        .ok_or_else(|| anyhow!("invalid date {date}"))
}

fn year_month(date: NaiveDate) -> anyhow::Result<YearMonth> {
    let parts = || {
        Some((
            u16::try_from(date.year()).ok()?,
            u8::try_from(date.month()).ok()?,
        ))
    };
    parts()
        .and_then(|(year, month)| YearMonth::new(year, month))
        .ok_or_else(|| anyhow!("invalid date {date}"))
}

/// Calendar months entirely between two days, both included.
fn whole_months(from: NaiveDate, to: NaiveDate) -> anyhow::Result<Vec<YearMonth>> {
    let end = to.succ_opt().ok_or_else(|| anyhow!("invalid date {to}"))?;
    let mut month = year_month(from)?;
    if from.day() != 1 {
        month = month.next();
    }
    // The month of the day after the period is never complete.
    let end = year_month(end)?;
    let mut months = Vec::new();
    while month < end {
        months.push(month);
        month = month.next();
    }
    Ok(months)
}

/// Whole calendar months when the period is made of them; days otherwise.
fn period_length(from: NaiveDate, to: NaiveDate) -> anyhow::Result<PeriodLength> {
    let end = to.succ_opt().ok_or_else(|| anyhow!("invalid date {to}"))?;
    let count = |n: i64| {
        u32::try_from(n)
            .ok()
            .and_then(NonZeroU32::new)
            .ok_or_else(|| anyhow!("period from {from} to {to} is empty"))
    };
    if from.day() == 1 && end.day() == 1 {
        let months = |d: NaiveDate| i64::from(d.year()) * 12 + i64::from(d.month());
        Ok(PeriodLength::Months(count(months(end) - months(from))?))
    } else {
        Ok(PeriodLength::Days(count((end - from).num_days())?))
    }
}

/// Converts a stored rule set into engine rules, validating every rate and share.
pub fn to_engine_rules(set: &RuleSet) -> anyhow::Result<Rules> {
    let mut brackets = Vec::with_capacity(set.brackets.len());
    for b in &set.brackets {
        let annex = Annex::from_code(&b.annex)
            .ok_or_else(|| anyhow!("unknown annex {:?} in {}", b.annex, set.version))?;
        let number = u8::try_from(b.number)
            .ok()
            .filter(|n| (1..=6).contains(n))
            .ok_or_else(|| anyhow!("bracket number {} out of 1..=6", b.number))?;
        brackets.push(SimplesBracket {
            annex,
            number,
            rbt12_limit: Money::new(b.rbt12_limit),
            nominal_rate: TaxRate::new(b.nominal_rate)?,
            deduction: Money::new(b.deduction),
            apportionment: Apportionment {
                cbs: Fraction::new(b.cbs_share)?,
                ibs: Fraction::new(b.ibs_share)?,
                icms_iss: b.icms_iss_share.map(Fraction::new).transpose()?,
            },
            iss_cap: match &b.iss_cap {
                Some(cap) => Some(IssCap {
                    above: TaxRate::new(cap.above)?,
                    iss_rate: TaxRate::new(cap.iss_rate)?,
                    cbs: Fraction::new(cap.cbs_share)?,
                    ibs: Fraction::new(cap.ibs_share)?,
                }),
                None => None,
            },
        });
    }
    let rate_reductions = set
        .rate_reductions
        .iter()
        .map(|(kind, reduction)| {
            let kind = RateReduction::from_code(kind)
                .ok_or_else(|| anyhow!("unknown rate reduction {kind:?} in {}", set.version))?;
            Ok((kind, Fraction::new(*reduction)?))
        })
        .collect::<anyhow::Result<BTreeMap<_, _>>>()?;
    Ok(Rules {
        version: set.version.clone(),
        effective_from: set.effective_from.to_string(),
        cbs_rate: TaxRate::new(set.cbs_rate)?,
        ibs_rate: TaxRate::new(set.ibs_rate)?,
        revenue_sublimit: set.revenue_sublimit.map(Money::new),
        rate_reductions,
        brackets,
    })
}

/// Reads a rules file, checks that the engine accepts it and saves it, not validated. `replaces`
/// is the version it takes the place of, if any.
pub async fn load_rules(
    pool: &PgPool,
    json: &str,
    replaces: Option<&str>,
) -> anyhow::Result<RuleSet> {
    let set: RuleSet = serde_json::from_str(json).context("invalid rules file")?;
    if set.validated || set.validated_by.is_some() || set.validated_on.is_some() {
        bail!(
            "rule set {}: a file cannot say it is validated; use validate-rules",
            set.version
        );
    }
    if set.brackets.is_empty() && !set.test_rates {
        bail!("rule set {} has no brackets", set.version);
    }
    if set.test_rates && !set.brackets.is_empty() {
        bail!(
            "rule set {} has test rates only, so it cannot have brackets",
            set.version
        );
    }
    to_engine_rules(&set)
        .and_then(|rules| Ok(rules.check()?))
        .with_context(|| format!("rule set {}", set.version))?;
    Ok(db::rules::save_rule_set(pool, &set, replaces).await?)
}

/// Records the accountant's validation of a rule set, with the date of the signed document.
pub async fn validate_rules(
    pool: &PgPool,
    version: &str,
    by: &str,
    on: NaiveDate,
) -> anyhow::Result<RuleSet> {
    if by.trim().is_empty() {
        bail!("a validation needs the name of the accountant");
    }
    // Every Brazilian time zone is behind UTC, so a later date is a typing mistake.
    if on > Utc::now().date_naive() {
        bail!("the validation date {on} is in the future");
    }
    Ok(db::rules::validate_rule_set(pool, version, by.trim(), on).await?)
}

/// The CBS and IBS rates being tested on `date`; `None` when the taxes were being collected.
fn test_rates_on(periods: &[TestRates], date: NaiveDate) -> anyhow::Result<Option<CbsIbsRates>> {
    periods
        .iter()
        .find(|p| p.effective_from <= date && p.effective_to.is_none_or(|end| date <= end))
        .map(|p| {
            Ok(CbsIbsRates {
                cbs: TaxRate::new(p.cbs_rate)?,
                ibs: TaxRate::new(p.ibs_rate)?,
            })
        })
        .transpose()
}

/// Splits the period's invoices into sales, purchases and returns for the engine.
pub fn split_documents(
    documents: &[db::comparison::PeriodDocument],
    company_cnpj: &str,
    test_periods: &[TestRates],
) -> anyhow::Result<PeriodInvoices> {
    let brasilia = FixedOffset::east_opt(BRASILIA_OFFSET_SECONDS).ok_or(anyhow!("offset"))?;
    let mut invoices = PeriodInvoices::default();
    for d in documents {
        let issued_by_company = d.issuer_cnpj.trim() == company_cnpj;
        let issued_on = d.issued_at.with_timezone(&brasilia).date_naive();
        let month = year_month(issued_on)?;
        let sale = || Sale {
            month,
            amount: Money::new(d.revenue),
            buyer: if issued_by_company {
                match (d.recipient_kind.as_deref(), &d.recipient_tax_id) {
                    (Some("cnpj"), Some(cnpj)) => Buyer::Company {
                        cnpj: cnpj.trim().to_owned(),
                    },
                    _ => Buyer::Individual,
                }
            } else {
                Buyer::Company {
                    cnpj: d.issuer_cnpj.trim().to_owned(),
                }
            },
            // On an invoice issued by the buyer, the CFOP is the buyer's.
            by_cfop: if issued_by_company {
                d.cfops
                    .iter()
                    .cloned()
                    .zip(d.cfop_revenues.iter().copied().map(Money::new))
                    .collect()
            } else {
                Vec::new()
            },
        };
        let test_rates = test_rates_on(test_periods, issued_on)?;
        // On an entry the company issues itself, the CRT is the company's, not the supplier's.
        let from_supplier = |code: Option<i16>| code.filter(|_| !issued_by_company);
        let purchase = || Purchase {
            total: Money::new(d.total),
            cbs: Money::new(d.cbs),
            ibs: Money::new(d.ibs),
            simples_cbs: Money::new(d.simples_cbs),
            simples_ibs: Money::new(d.simples_ibs),
            supplier_crt: from_supplier(d.issuer_crt),
            supplier_ibs_cbs_regime: from_supplier(d.issuer_ibs_cbs_regime),
            test_rates,
            cbs_ibs_informed: d.cbs_ibs_informed,
            net_amount: Money::new(d.revenue),
            icms: Money::new(d.icms),
            pis: Money::new(d.pis),
            cofins: Money::new(d.cofins),
        };
        match (d.direction.as_str(), d.purpose.as_str()) {
            ("outbound", "normal" | "complementary") => invoices.sales.push(sale()),
            ("inbound", "return") => invoices.sale_returns.push(sale()),
            ("inbound", "normal" | "complementary") => invoices.purchases.push(purchase()),
            ("outbound", "return") => invoices.purchase_returns.push(purchase()),
            _ => invoices.needs_review_count += 1,
        }
    }
    Ok(invoices)
}

/// The RBT12 of a calculation and where it came from.
struct Rbt12 {
    value: Money,
    source: Rbt12Source,
    invoices: Option<u32>,
    empty_months: Vec<YearMonth>,
}

/// RBT12 from the invoices of its window. `open_from`: first day the company was open in it.
fn rbt12_from_invoices(
    basis: Rbt12Basis,
    invoices: &PeriodInvoices,
    open_from: NaiveDate,
    cfops: &SaleCfops,
) -> anyhow::Result<Rbt12> {
    let (revenue, count) = invoices.net_revenue(cfops);
    let (value, source, last) = match basis {
        Rbt12Basis::TwelveMonths(_, last) => (revenue, Rbt12Source::Computed, last),
        Rbt12Basis::SinceStart(first, last) => {
            let period = period_length(first, last)?;
            let source = Rbt12Source::Proportional { revenue, period };
            (period.annualize(revenue), source, last)
        }
        Rbt12Basis::FirstBracket => bail!("the first bracket has no window"),
    };
    Ok(Rbt12 {
        value,
        source,
        invoices: Some(count),
        empty_months: invoices.months_without_sales(&whole_months(open_from, last)?, cfops),
    })
}

/// A wrong date would silently drop invoices, so it is refused instead.
async fn check_activity_start(
    pool: &PgPool,
    company_id: Uuid,
    opened: NaiveDate,
    period_to: NaiveDate,
) -> anyhow::Result<()> {
    if opened > period_to {
        bail!("the company was opened on {opened}, after the period ends on {period_to}");
    }
    let opened_at = day_start(opened)?;
    match db::comparison::first_invoice_at(pool, company_id).await? {
        Some(first) if first < opened_at => {
            let day = first.with_timezone(&opened_at.timezone()).date_naive();
            bail!("the company has an invoice from {day}, before its activity start on {opened}")
        }
        _ => Ok(()),
    }
}

/// Runs the comparison for a company and period and stores it.
pub async fn run(
    pool: &PgPool,
    payload: &RecalculationPayload,
) -> anyhow::Result<ComparisonOutcome> {
    let RecalculationPayload {
        company_id,
        period_from,
        period_to,
        rules_on,
    } = *payload;
    if period_to < period_from {
        bail!("period_to {period_to} is before period_from {period_from}");
    }
    if let Some(day) = rules_on.filter(|day| *day < period_from) {
        bail!("rules_on {day} is before period_from {period_from}");
    }
    let company = db::companies::get_company(pool, company_id).await?;
    let activity_start = company.activity_started_on;
    if let Some(opened) = activity_start {
        check_activity_start(pool, company_id, opened, period_to).await?;
    }
    // Time before the company existed would only dilute its results.
    let period_from = activity_start.map_or(period_from, |opened| opened.max(period_from));
    let rules_on = rules_on.unwrap_or(period_from).max(period_from);
    let annex = Annex::from_code(&company.annex)
        .ok_or_else(|| anyhow!("company has unknown annex {:?}", company.annex))?;

    let set = db::rules::rule_set_on(pool, rules_on)
        .await?
        .ok_or_else(|| anyhow!("no rule set in force on {rules_on}"))?;
    if set.test_rates {
        bail!(
            "CBS and IBS were only being tested on {rules_on} (rule set {}); to decide a later \
             semester from these invoices, set rules_on to the day the option takes effect",
            set.version
        );
    }
    let rules = to_engine_rules(&set)?;
    if !set.validated {
        warn!(version = %set.version, "rule set not validated by an accountant");
    }

    let settings = settings::effective(pool, &company).await?;
    let test_periods = db::rules::test_rates(pool).await?;
    let load = async |start: NaiveDate, last: NaiveDate| {
        let (from, to) = period_bounds(start, last)?;
        let documents = db::comparison::period_documents(pool, company_id, from, to).await?;
        split_documents(&documents, company.cnpj.trim(), &test_periods)
    };

    let rbt12 = match company.rbt12 {
        Some(value) => Rbt12 {
            value: Money::new(value),
            source: Rbt12Source::Entered,
            invoices: None,
            empty_months: Vec::new(),
        },
        None => {
            let projected = rules_on > period_to;
            let basis = rbt12_basis(period_from, period_to, projected, activity_start)?;
            match basis {
                Rbt12Basis::FirstBracket => Rbt12 {
                    value: Money::ZERO,
                    source: Rbt12Source::FirstBracket,
                    invoices: None,
                    empty_months: Vec::new(),
                },
                Rbt12Basis::TwelveMonths(start, last) | Rbt12Basis::SinceStart(start, last) => {
                    let invoices = load(start, last).await?;
                    // The month of opening is incomplete, unless it was opened on day 1.
                    let open_from = activity_start.map_or(start, |opened| opened.max(start));
                    rbt12_from_invoices(basis, &invoices, open_from, &settings.values.sale_cfops)?
                }
            }
        }
    };
    let invoices = load(period_from, period_to).await?;

    let classifications = db::comparison::customer_classifications(pool, company_id).await?;
    let cnpjs = |only_simples: bool| -> HashSet<String> {
        classifications
            .iter()
            .filter(|c| !only_simples || c.regime == "simples")
            .map(|c| c.customer_cnpj.trim().to_owned())
            .collect()
    };
    let profile = CompanyProfile {
        annex,
        rbt12: rbt12.value,
        rbt12_source: rbt12.source,
        rbt12_empty_months: rbt12.empty_months,
        simples_customers: cnpjs(true),
        classified_customers: cnpjs(false),
    };

    let period = Period {
        length: period_length(period_from, period_to)?,
        whole_months: whole_months(period_from, period_to)?,
    };
    let aggregation = aggregate(&profile, &period, &invoices, &rules, &settings.values)?;
    let comparison = compare(&aggregation.input, &rules, &settings.values)?;

    let input = StoredInput {
        period_from,
        period_to,
        rules_on,
        rbt12_source: rbt12.source,
        rbt12_invoices: rbt12.invoices,
        activity_started_on: activity_start,
        settings,
        aggregation,
    };
    let calculation_id = db::comparison::save_comparison(
        pool,
        &db::comparison::NewCalculation {
            company_id,
            period_from,
            period_to,
            rules_version: set.version.clone(),
            rules_validated: set.validated,
            engine_version: engine::ENGINE_VERSION.to_owned(),
            input: serde_json::to_value(&input)?,
            result: serde_json::to_value(&comparison)?,
        },
    )
    .await?;

    info!(
        company = %company_id,
        calculation = %calculation_id,
        recommendation = ?comparison.recommendation,
        confidence = ?comparison.confidence,
        "comparison stored"
    );
    Ok(ComparisonOutcome {
        calculation_id,
        rules_version: set.version,
        rules_validated: set.validated,
        input,
        comparison,
    })
}

/// First and last day of the half-year containing `date` (the Simples option is per semester).
pub fn semester_of(date: NaiveDate) -> (NaiveDate, NaiveDate) {
    let (start_month, end_month, end_day) = if date.month() <= 6 {
        (1, 6, 30)
    } else {
        (7, 12, 31)
    };
    let year = date.year();
    (
        NaiveDate::from_ymd_opt(year, start_month, 1).unwrap_or(date),
        NaiveDate::from_ymd_opt(year, end_month, end_day).unwrap_or(date),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
    }

    #[test]
    fn period_bounds_cover_whole_days_in_brasilia() {
        let (from, to) = period_bounds(date(2027, 1, 1), date(2027, 1, 31)).expect("bounds");
        assert_eq!(from.to_rfc3339(), "2027-01-01T00:00:00-03:00");
        assert_eq!(to.to_rfc3339(), "2027-02-01T00:00:00-03:00");
    }

    #[test]
    fn rbt12_window_skips_the_previous_month_from_2027_on() {
        assert_eq!(
            rbt12_window(date(2027, 3, 1)).expect("window"),
            (date(2026, 2, 1), date(2027, 1, 31))
        );
        // Any day of the month gives the same window.
        assert_eq!(
            rbt12_window(date(2027, 7, 15)).expect("window"),
            (date(2026, 6, 1), date(2027, 5, 31))
        );
        assert_eq!(
            rbt12_window(date(2026, 12, 1)).expect("window"),
            (date(2025, 12, 1), date(2026, 11, 30))
        );
    }

    #[test]
    fn projection_uses_the_last_twelve_months() {
        assert_eq!(
            projected_rbt12_window(date(2027, 2, 28)).expect("window"),
            (date(2026, 3, 1), date(2027, 2, 28))
        );
    }

    /// Company opened on 2027-03-10: March is the 1st month of activity.
    #[test]
    fn rbt12_basis_follows_the_months_of_activity() {
        let opened = Some(date(2027, 3, 10));
        let first = date(2027, 3, 1);
        let of_month = |y, m| {
            let start = date(y, m, 1);
            let end = start + Months::new(1) - chrono::Days::new(1);
            rbt12_basis(start, end, false, opened).expect("basis")
        };
        // 1st and 2nd months.
        assert_eq!(of_month(2027, 3), Rbt12Basis::FirstBracket);
        assert_eq!(of_month(2027, 4), Rbt12Basis::FirstBracket);
        // From the 3rd, the months before the previous one.
        assert_eq!(
            of_month(2027, 5),
            Rbt12Basis::SinceStart(first, date(2027, 3, 31))
        );
        // 13th month: eleven months of history.
        assert_eq!(
            of_month(2028, 3),
            Rbt12Basis::SinceStart(first, date(2028, 1, 31))
        );
        // 14th month: the general rule.
        assert_eq!(
            of_month(2028, 4),
            Rbt12Basis::TwelveMonths(first, date(2028, 2, 29))
        );
    }

    #[test]
    fn rbt12_basis_of_a_longer_period_in_a_new_company_uses_its_last_month() {
        let basis = |opened| {
            rbt12_basis(date(2027, 3, 1), date(2027, 12, 31), false, opened).expect("basis")
        };
        assert_eq!(
            basis(Some(date(2027, 3, 1))),
            Rbt12Basis::SinceStart(date(2027, 3, 1), date(2027, 10, 31))
        );
        // An older company, or one whose opening day nobody informed, uses the first month.
        let general = Rbt12Basis::TwelveMonths(date(2026, 2, 1), date(2027, 1, 31));
        assert_eq!(basis(Some(date(2020, 1, 1))), general);
        assert_eq!(basis(None), general);
    }

    #[test]
    fn rbt12_projection_of_a_new_company_uses_all_its_months() {
        let basis =
            |opened| rbt12_basis(date(2027, 1, 1), date(2027, 2, 28), true, opened).expect("basis");
        assert_eq!(
            basis(Some(date(2026, 11, 20))),
            Rbt12Basis::SinceStart(date(2026, 11, 1), date(2027, 2, 28))
        );
        assert_eq!(
            basis(Some(date(2026, 3, 1))),
            Rbt12Basis::TwelveMonths(date(2026, 3, 1), date(2027, 2, 28))
        );
    }

    #[test]
    fn whole_months_leave_out_the_incomplete_ones() {
        let months = |from, to| -> Vec<String> {
            let months = whole_months(from, to).expect("months");
            months.iter().map(ToString::to_string).collect()
        };
        assert_eq!(
            months(date(2026, 11, 1), date(2027, 1, 31)),
            ["2026-11", "2026-12", "2027-01"]
        );
        assert_eq!(months(date(2026, 11, 2), date(2027, 1, 30)), ["2026-12"]);
        assert!(months(date(2027, 1, 5), date(2027, 1, 31)).is_empty());
        assert!(months(date(2027, 1, 5), date(2027, 1, 20)).is_empty());
    }

    #[test]
    fn period_length_in_months_or_days() {
        let n = |v| NonZeroU32::new(v).expect("not zero");
        for (from, to, expected) in [
            (
                date(2027, 1, 1),
                date(2027, 1, 31),
                PeriodLength::Months(n(1)),
            ),
            (
                date(2026, 3, 1),
                date(2027, 2, 28),
                PeriodLength::Months(n(12)),
            ),
            (
                date(2027, 1, 10),
                date(2027, 1, 19),
                PeriodLength::Days(n(10)),
            ),
            (
                date(2027, 1, 1),
                date(2027, 1, 30),
                PeriodLength::Days(n(30)),
            ),
        ] {
            assert_eq!(period_length(from, to).expect("length"), expected);
        }
    }

    #[test]
    fn semester_boundaries() {
        assert_eq!(
            semester_of(date(2027, 3, 15)),
            (date(2027, 1, 1), date(2027, 6, 30))
        );
        assert_eq!(
            semester_of(date(2027, 7, 1)),
            (date(2027, 7, 1), date(2027, 12, 31))
        );
    }

    #[test]
    fn dev_test_rates_file_is_accepted() {
        let json = include_str!("../../../../dev/rules/dev-2026-test-rates.json");
        let set: RuleSet = serde_json::from_str(json).expect("parses");
        assert!(set.test_rates && set.brackets.is_empty());
        to_engine_rules(&set).expect("valid rates");
        // The test period ends the day before the 2027 rules start.
        let next: RuleSet =
            serde_json::from_str(include_str!("../../../../rules/2027.1.json")).expect("parses");
        assert_eq!(
            set.effective_to.and_then(|d| d.succ_opt()),
            Some(next.effective_from)
        );
    }

    #[test]
    fn out_of_range_rate_is_rejected() {
        let json = include_str!("../../../../rules/2027.1.json").replace("\"0.104\"", "\"10.4\"");
        let set: RuleSet = serde_json::from_str(&json).expect("parses");
        assert!(to_engine_rules(&set).is_err());
    }

    #[test]
    fn splits_documents_by_direction_purpose_and_issuer() {
        const COMPANY: &str = "12345678000199";
        const OTHER: &str = "98765432000155";
        let doc =
            |direction: &str, purpose: &str, issuer: &str, recipient: Option<(&str, &str)>| {
                db::comparison::PeriodDocument {
                    direction: direction.into(),
                    purpose: purpose.into(),
                    total: dec!(12),
                    revenue: dec!(10),
                    cbs: dec!(1),
                    ibs: dec!(0),
                    simples_cbs: dec!(0),
                    simples_ibs: dec!(0),
                    issuer_cnpj: issuer.into(),
                    issuer_crt: Some(3),
                    issuer_ibs_cbs_regime: None,
                    recipient_kind: recipient.map(|(kind, _)| kind.into()),
                    recipient_tax_id: recipient.map(|(_, id)| id.into()),
                    // 23:30 on December 31 in Brasília, already January in UTC.
                    issued_at: "2027-01-01T02:30:00Z".parse().expect("timestamp"),
                    icms: dec!(0),
                    pis: dec!(0),
                    cofins: dec!(0),
                    cbs_ibs_informed: true,
                    cfops: vec!["5102".into()],
                    cfop_revenues: vec![dec!(10)],
                }
            };
        let company = Some(("cnpj", COMPANY));
        let other = Some(("cnpj", OTHER));
        let other_buyer = Buyer::Company { cnpj: OTHER.into() };

        let test_2026 = TestRates {
            effective_from: date(2026, 1, 1),
            effective_to: Some(date(2026, 12, 31)),
            cbs_rate: dec!(0.009),
            ibs_rate: dec!(0.001),
        };
        let invoices = split_documents(
            &[
                doc("outbound", "normal", COMPANY, other),
                doc("outbound", "normal", COMPANY, Some(("cpf", "12345678909"))),
                doc("outbound", "complementary", COMPANY, None),
                // The customer returns goods with its own invoice; a consumer cannot, so the
                // company issues the entry.
                doc("inbound", "return", OTHER, company),
                doc("inbound", "return", COMPANY, None),
                doc("inbound", "normal", OTHER, company),
                doc("inbound", "normal", COMPANY, None),
                doc("outbound", "return", COMPANY, other),
                doc("outbound", "debit_note", COMPANY, other),
                doc("inbound", "adjustment", COMPANY, None),
            ],
            COMPANY,
            &[test_2026],
        )
        .expect("splits");

        let buyers: Vec<&Buyer> = invoices.sales.iter().map(|s| &s.buyer).collect();
        assert_eq!(
            buyers,
            [&other_buyer, &Buyer::Individual, &Buyer::Individual]
        );
        assert_eq!(invoices.sales[0].amount, Money::new(dec!(10)));
        assert_eq!(invoices.sale_returns[0].buyer, other_buyer);
        assert_eq!(invoices.sale_returns[1].buyer, Buyer::Individual);
        assert_eq!(invoices.purchases[0].supplier_crt, Some(3));
        assert_eq!(invoices.purchases[0].total, Money::new(dec!(12)));
        assert_eq!(invoices.purchases[1].supplier_crt, None);
        // The day of issue is Brasília's, so this is still a 2026 invoice.
        assert!(invoices.purchases[0].test_rates.is_some());
        // Only invoices issued by the company carry its CFOP.
        assert_eq!(
            invoices.sales[0].by_cfop,
            [("5102".to_owned(), Money::new(dec!(10)))]
        );
        assert!(invoices.sale_returns[0].by_cfop.is_empty());
        assert_eq!(invoices.purchase_returns.len(), 1);
        assert_eq!(invoices.needs_review_count, 2);
    }
}
