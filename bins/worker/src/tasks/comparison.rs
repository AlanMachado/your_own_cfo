//! Recalculation job: compares the pure and hybrid regimes from a period's invoices and
//! stores the result with its inputs and rule version (RN-13).

use std::collections::HashSet;

use anyhow::{Context, anyhow, bail};
use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate};
use db::PgPool;
use db::rules::RuleSet;
use engine::{
    Aggregation, Annex, Apportionment, Buyer, Comparison, Fraction, Money, Purchase, Rules, Sale,
    SimplesBracket, TaxRate, aggregate, compare,
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use uuid::Uuid;

/// Brazil has had no daylight saving time since 2019; every period boundary is local midnight.
const BRASILIA_OFFSET_SECONDS: i32 = -3 * 3600;

/// Payload of a `JobKind::Recalculation` job. Both dates are inclusive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecalculationPayload {
    pub company_id: Uuid,
    pub period_from: NaiveDate,
    pub period_to: NaiveDate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rbt12Source {
    /// Typed by the accountant on the company.
    Entered,
    /// Sum of sales in the 12 months before the period.
    Computed,
}

/// What is stored in `calculation.input`: everything needed to redo the calculation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredInput {
    pub period_from: NaiveDate,
    pub period_to: NaiveDate,
    pub rbt12_source: Rbt12Source,
    /// Sales invoices behind a computed RBT12.
    pub rbt12_invoices: Option<i64>,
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

/// The 12 months before the period: `[from − 12 months, from)`.
fn rbt12_window(from: NaiveDate) -> anyhow::Result<(NaiveDate, NaiveDate)> {
    let start = from
        .checked_sub_months(Months::new(12))
        .ok_or_else(|| anyhow!("invalid date {from}"))?;
    let last = from
        .pred_opt()
        .ok_or_else(|| anyhow!("invalid date {from}"))?;
    Ok((start, last))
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
            },
        });
    }
    Ok(Rules {
        version: set.version.clone(),
        effective_from: set.effective_from.to_string(),
        cbs_rate: TaxRate::new(set.cbs_rate)?,
        ibs_rate: TaxRate::new(set.ibs_rate)?,
        brackets,
    })
}

/// Reads a rules file, checks that the engine accepts it and saves it.
pub async fn load_rules(pool: &PgPool, json: &str) -> anyhow::Result<RuleSet> {
    let set: RuleSet = serde_json::from_str(json).context("invalid rules file")?;
    if set.brackets.is_empty() {
        bail!("rule set {} has no brackets", set.version);
    }
    to_engine_rules(&set).with_context(|| format!("rule set {}", set.version))?;
    db::rules::save_rule_set(pool, &set).await?;
    Ok(set)
}

/// Splits the period's invoices into sales and purchases for the engine.
pub fn split_documents(documents: &[db::comparison::PeriodDocument]) -> (Vec<Sale>, Vec<Purchase>) {
    let mut sales = Vec::new();
    let mut purchases = Vec::new();
    for d in documents {
        if d.direction == "outbound" {
            let buyer = match (d.recipient_kind.as_deref(), &d.recipient_tax_id) {
                (Some("cnpj"), Some(cnpj)) => Buyer::Company {
                    cnpj: cnpj.trim().to_owned(),
                },
                _ => Buyer::Individual,
            };
            sales.push(Sale {
                total: Money::new(d.total),
                buyer,
            });
        } else {
            purchases.push(Purchase {
                total: Money::new(d.total),
                cbs: Money::new(d.cbs),
                ibs: Money::new(d.ibs),
                issuer_crt: d.issuer_crt,
            });
        }
    }
    (sales, purchases)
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
    } = *payload;
    if period_to < period_from {
        bail!("period_to {period_to} is before period_from {period_from}");
    }
    let company = db::companies::get_company(pool, company_id).await?;
    let annex = Annex::from_code(&company.annex)
        .ok_or_else(|| anyhow!("company has unknown annex {:?}", company.annex))?;

    let set = db::rules::rule_set_on(pool, period_from)
        .await?
        .ok_or_else(|| anyhow!("no rule set in force on {period_from}"))?;
    let rules = to_engine_rules(&set)?;
    if !set.validated {
        warn!(version = %set.version, "rule set not validated by an accountant");
    }

    let (rbt12, rbt12_source, rbt12_invoices) = match company.rbt12 {
        Some(value) => (Money::new(value), Rbt12Source::Entered, None),
        None => {
            let (start, last) = rbt12_window(period_from)?;
            let (from, to) = period_bounds(start, last)?;
            let (total, count) = db::comparison::sales_total(pool, company_id, from, to).await?;
            (Money::new(total), Rbt12Source::Computed, Some(count))
        }
    };

    let (from, to) = period_bounds(period_from, period_to)?;
    let documents = db::comparison::period_documents(pool, company_id, from, to).await?;
    let (sales, purchases) = split_documents(&documents);

    let classifications = db::comparison::customer_classifications(pool, company_id).await?;
    let simples: HashSet<String> = classifications
        .iter()
        .filter(|c| c.regime == "simples")
        .map(|c| c.customer_cnpj.trim().to_owned())
        .collect();
    let classified: HashSet<String> = classifications
        .iter()
        .map(|c| c.customer_cnpj.trim().to_owned())
        .collect();

    let aggregation = aggregate(annex, rbt12, &sales, &purchases, &simples, &classified)?;
    let comparison = compare(&aggregation.input, &rules)?;

    let input = StoredInput {
        period_from,
        period_to,
        rbt12_source,
        rbt12_invoices,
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
    fn rbt12_window_is_the_twelve_previous_months() {
        assert_eq!(
            rbt12_window(date(2027, 7, 1)).expect("window"),
            (date(2026, 7, 1), date(2027, 6, 30))
        );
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
    fn dev_rules_file_is_accepted_by_the_engine() {
        let json = include_str!("../../../../dev/rules/dev-2027-annex-i-unvalidated.json");
        let set: RuleSet = serde_json::from_str(json).expect("parses");
        let rules = to_engine_rules(&set).expect("valid rules");
        assert!(!set.validated);
        assert_eq!(rules.total_rate().expect("rate").value(), dec!(0.105));
    }

    #[test]
    fn out_of_range_rate_is_rejected() {
        let json = include_str!("../../../../dev/rules/dev-2027-annex-i-unvalidated.json")
            .replace("\"0.104\"", "\"10.4\"");
        let set: RuleSet = serde_json::from_str(&json).expect("parses");
        assert!(to_engine_rules(&set).is_err());
    }

    #[test]
    fn splits_sales_and_purchases() {
        let doc = |direction: &str, kind: Option<&str>, id: Option<&str>| {
            db::comparison::PeriodDocument {
                direction: direction.into(),
                total: dec!(10),
                cbs: dec!(1),
                ibs: dec!(0),
                issuer_crt: Some(3),
                recipient_tax_id: id.map(Into::into),
                recipient_kind: kind.map(Into::into),
            }
        };
        let (sales, purchases) = split_documents(&[
            doc("outbound", Some("cnpj"), Some("98765432000155")),
            doc("outbound", Some("cpf"), Some("12345678909")),
            doc("outbound", None, None),
            doc("inbound", Some("cnpj"), Some("12345678000199")),
        ]);
        assert_eq!(
            sales[0].buyer,
            Buyer::Company {
                cnpj: "98765432000155".into()
            }
        );
        assert_eq!(sales[1].buyer, Buyer::Individual);
        assert_eq!(sales[2].buyer, Buyer::Individual);
        assert_eq!(purchases.len(), 1);
    }
}
