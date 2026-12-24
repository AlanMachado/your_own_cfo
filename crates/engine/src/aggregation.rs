//! Turns a period's invoices into the comparison input (RN-04, RN-05, RN-10, RN-14).
//!
//! Pure: the caller loads the invoices (already without cancelled ones), the accountant's
//! customer classification and the settings, and passes them in.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::calendar::YearMonth;
use crate::comparison::{ComparisonInput, PeriodLength, Rbt12Source};
use crate::error::CalcError;
use crate::rules::{Annex, CbsIbsRates, Rules};
use crate::settings::{SaleCfops, Settings, TestPeriodCredit};
use crate::values::{Fraction, Money, TaxRate};

/// CRT ("Código de Regime Tributário") values that matter for credit (RN-05).
pub const CRT_SIMPLES: i16 = 1;
pub const CRT_SIMPLES_ABOVE_SUBLIMIT: i16 = 2;
pub const CRT_STANDARD_REGIME: i16 = 3;
/// `tpRegimeIBSCBS` of a Simples company that pays IBS and CBS under the standard regime.
pub const REGIME_HYBRID: i16 = 1;

/// Who bought, as the invoice shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Buyer {
    /// CPF on the invoice, or no recipient at all (NFC-e).
    Individual,
    Company {
        cnpj: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sale {
    /// Month of issue.
    pub month: YearMonth,
    /// Gross revenue of the invoice.
    pub amount: Money,
    pub buyer: Buyer,
    /// The same revenue split by CFOP. Empty when the CFOP is unknown or is not the
    /// company's (an invoice issued by the buyer): the CFOP setting does not apply then.
    pub by_cfop: Vec<(String, Money)>,
    /// A service sold abroad: service invoices have no CFOP to tell it.
    pub exported_service: bool,
}

impl Sale {
    /// Sold to another country, or returned from it: a service declared as exported, or goods
    /// with a CFOP starting with 7 (going out) or 3 (coming in).
    fn is_export(&self) -> bool {
        let abroad = self
            .by_cfop
            .iter()
            .any(|(cfop, _)| cfop.starts_with(['3', '7']));
        self.exported_service || abroad
    }

    /// Revenue that counts as a sale under the CFOP setting. `None` when nothing does.
    fn counted(&self, cfops: &SaleCfops) -> Option<Money> {
        let allowed = || self.by_cfop.iter().filter(|(cfop, _)| cfops.allows(cfop));
        match allowed().count() {
            0 if !self.by_cfop.is_empty() => None,
            // The invoice total is more reliable than the sum of its items.
            n if n == self.by_cfop.len() => Some(self.amount),
            _ => Some(allowed().map(|(_, amount)| *amount).sum()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Purchase {
    /// Invoice total, without the CBS and IBS charged on top.
    pub total: Money,
    /// CBS and IBS shown under the standard regime.
    pub cbs: Money,
    pub ibs: Money,
    /// CBS and IBS the supplier pays inside the DAS; already part of `total`.
    pub simples_cbs: Money,
    pub simples_ibs: Money,
    /// Supplier's CRT; `None` when unknown (e.g. an entry issued by the company).
    pub supplier_crt: Option<i16>,
    /// Supplier's `tpRegimeIBSCBS`.
    pub supplier_ibs_cbs_regime: Option<i16>,
    /// The CBS and IBS rates being tested when the invoice was issued; `None` when the
    /// taxes were already being collected.
    pub test_rates: Option<CbsIbsRates>,
    /// The invoice has the CBS and IBS group, even if the amounts are zero.
    pub cbs_ibs_informed: bool,
    /// Products, services and charges net of discounts, without IPI and ICMS-ST.
    pub net_amount: Money,
    pub icms: Money,
    pub iss: Money,
    pub pis: Money,
    pub cofins: Money,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Credit {
    /// Charged on top of the invoice total.
    OnTop(Money),
    /// Limited to what a Simples supplier owes; embedded in the invoice total.
    WithinTotal(Money),
    None,
}

/// How a credit was found, for the report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CreditOrigin {
    Shown,
    /// Test amounts brought to the rates in force.
    Converted,
    Estimated,
}

/// What a purchase's credit depends on besides the invoice.
#[derive(Clone, Copy, Debug)]
struct CreditPolicy {
    test_period: TestPeriodCredit,
    simples_supplier_rate: TaxRate,
    rates: CbsIbsRates,
    total_rate: TaxRate,
}

impl Purchase {
    fn supplier_in_simples(&self) -> bool {
        matches!(
            self.supplier_crt,
            Some(CRT_SIMPLES | CRT_SIMPLES_ABOVE_SUBLIMIT)
        )
    }

    /// Credit of a purchase (RN-05): what the supplier's own regime allows.
    fn credit(&self, policy: &CreditPolicy) -> (Credit, CreditOrigin) {
        let hybrid = self.supplier_ibs_cbs_regime == Some(REGIME_HYBRID);
        let simples = self.supplier_in_simples();
        let standard = self.supplier_crt == Some(CRT_STANDARD_REGIME) || (simples && hybrid);

        let found = if standard {
            self.shown_credit(policy)
        } else if simples {
            (self.simples_credit(), CreditOrigin::Shown)
        } else {
            (Credit::None, CreditOrigin::Shown)
        };
        let estimate = found.0 == Credit::None
            && self.test_rates.is_some()
            && policy.test_period == TestPeriodCredit::ConvertAndEstimate;
        if !estimate {
            return found;
        }

        // An invoice that informs zero CBS and IBS is exempt or zero-rated: nothing to estimate.
        let credit = if standard && !self.cbs_ibs_informed {
            let base = self.net_amount - self.icms - self.iss - self.pis - self.cofins;
            Credit::OnTop((base.max(Money::ZERO) * policy.total_rate).rounded())
        } else if simples && !standard {
            Credit::WithinTotal((self.total * policy.simples_supplier_rate).rounded())
        } else {
            Credit::None
        };
        match credit {
            Credit::OnTop(value) | Credit::WithinTotal(value) if value.is_zero() => found,
            Credit::None => found,
            _ => (credit, CreditOrigin::Estimated),
        }
    }

    /// Credit to reverse when a purchase is returned. The company itself may issue the
    /// return, so the issuer's CRT says nothing about the supplier; the tax groups do,
    /// because they mirror the original invoice. For the same reason, a return without
    /// those groups cannot be estimated and reverses no credit.
    fn returned_credit(&self, policy: &CreditPolicy) -> Credit {
        match self.simples_credit() {
            Credit::None => self.shown_credit(policy).0,
            credit => credit,
        }
    }

    fn shown_credit(&self, policy: &CreditPolicy) -> (Credit, CreditOrigin) {
        let shown = self.cbs + self.ibs;
        if shown.is_zero() {
            return (Credit::None, CreditOrigin::Shown);
        }
        match self.converted(policy) {
            Some(value) => (Credit::OnTop(value), CreditOrigin::Converted),
            None => (Credit::OnTop(shown), CreditOrigin::Shown),
        }
    }

    /// The test amounts at the rates in force. Keeps reduced rates, because the amounts
    /// already carry the reduction.
    fn converted(&self, policy: &CreditPolicy) -> Option<Money> {
        let test = self
            .test_rates
            .filter(|_| policy.test_period != TestPeriodCredit::AsShown)?;
        // An invoice issued near the end of the test may already carry the full rates, about
        // ten times the test ones. Converting it would multiply a real amount.
        let test_tax = self.total * test.cbs + self.total * test.ibs;
        if self.cbs + self.ibs > test_tax + test_tax {
            return None;
        }
        let cbs = self.cbs.at_rate(test.cbs, policy.rates.cbs)?;
        let ibs = self.ibs.at_rate(test.ibs, policy.rates.ibs)?;
        Some(cbs.rounded() + ibs.rounded())
    }

    fn simples_credit(&self) -> Credit {
        let owed = self.simples_cbs + self.simples_ibs;
        if owed.is_zero() {
            Credit::None
        } else {
            Credit::WithinTotal(owed)
        }
    }

    fn ensure_valid(&self) -> Result<(), CalcError> {
        self.total.ensure_non_negative("purchase.total")?;
        (self.cbs + self.ibs).ensure_non_negative("purchase.cbs_ibs")?;
        let owed = self.simples_cbs + self.simples_ibs;
        owed.ensure_non_negative("purchase.simples_cbs_ibs")?;
        (self.total - owed).ensure_non_negative("purchase.total_minus_simples_cbs_ibs")?;
        Ok(())
    }
}

/// The period's invoices, split by what they mean for the company.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeriodInvoices {
    pub sales: Vec<Sale>,
    /// Sales returned by customers in the period, whenever the sale was made.
    pub sale_returns: Vec<Sale>,
    pub purchases: Vec<Purchase>,
    /// Purchases the company returned to suppliers.
    pub purchase_returns: Vec<Purchase>,
    /// Adjustment, credit and debit notes: left out and reported, for the accountant to review.
    pub needs_review_count: u32,
}

impl PeriodInvoices {
    /// Net domestic revenue: counted sales less returns, never below zero, and how many invoices
    /// it covers. Used for a computed RBT12, so it follows the same rules as the comparison.
    /// Exports have an RBT12 of their own (LC 123, art. 3, § 15).
    pub fn net_revenue(&self, cfops: &SaleCfops) -> (Money, u32) {
        let mut count = 0;
        let mut total = Money::ZERO;
        let domestic = self.sales.iter().filter(|s| !s.is_export());
        for amount in domestic.filter_map(|s| s.counted(cfops)) {
            total = total + amount;
            count += 1;
        }
        for sale_return in self.sale_returns.iter().filter(|s| !s.is_export()) {
            total = total - sale_return.amount;
            count += 1;
        }
        (total.max(Money::ZERO), count)
    }

    /// Which of `months` have no sale that counts under the CFOP setting. In a company that
    /// is open, that usually means invoices nobody imported.
    pub fn months_without_sales(&self, months: &[YearMonth], cfops: &SaleCfops) -> Vec<YearMonth> {
        let with_sales: BTreeSet<YearMonth> = self
            .sales
            .iter()
            .filter(|s| s.counted(cfops).is_some())
            .map(|s| s.month)
            .collect();
        months
            .iter()
            .copied()
            .filter(|m| !with_sales.contains(m))
            .collect()
    }
}

/// The time the invoices cover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Period {
    pub length: PeriodLength,
    /// Calendar months entirely inside the period: each one should have sales.
    pub whole_months: Vec<YearMonth>,
}

/// The company, as far as the aggregation is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanyProfile {
    pub annex: Annex,
    pub rbt12: Money,
    pub rbt12_source: Rbt12Source,
    /// Months without sales behind an RBT12 that came from the invoices.
    pub rbt12_empty_months: Vec<YearMonth>,
    /// CNPJ customers the accountant marked as paying IBS and CBS in the DAS.
    pub simples_customers: HashSet<String>,
    /// Every CNPJ customer the accountant classified, whatever the regime.
    pub classified_customers: HashSet<String>,
}

/// How each part of the comparison input came out of the invoices, for the screen and
/// the report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregationSummary {
    pub sales_count: u32,
    pub sales_to_individuals_count: u32,
    pub sales_to_standard_regime_count: u32,
    pub sales_to_simples_count: u32,
    /// Exports, left out of the comparison and of `sales_count`.
    #[serde(default)]
    pub export_sales_count: u32,
    /// CNPJ sales counted as standard regime only because nobody classified the customer.
    pub assumed_standard_count: u32,
    /// Revenue left out by the CFOP setting (RN-14), by CFOP.
    pub excluded_revenue_by_cfop: BTreeMap<String, Money>,
    /// Sales counted in full because their CFOP is unknown, although the setting has a list.
    pub sales_without_cfop_count: u32,
    pub sale_returns_count: u32,
    /// Returns above the period's sales to the same kind of buyer, not deducted here.
    pub undeducted_sale_returns: Money,
    /// Purchases with full credit: standard-regime and hybrid suppliers.
    pub purchases_with_credit_count: u32,
    /// Purchases with credit limited to what the Simples supplier owes in the DAS.
    pub purchases_with_simples_credit_count: u32,
    pub purchases_without_credit_count: u32,
    /// Standard-regime suppliers whose invoice shows no CBS or IBS. Counted without credit.
    pub standard_suppliers_without_tax_count: u32,
    /// Simples suppliers whose invoice does not show what they owe of CBS and IBS in the DAS.
    /// Counted without credit too.
    #[serde(default)]
    pub simples_suppliers_without_tax_count: u32,
    /// CRT 3 suppliers with a pending Simples option: their credit may change.
    pub pending_option_suppliers_count: u32,
    /// Part of the credits that comes from test amounts brought to the rates in force.
    pub converted_credits: Money,
    /// Part of the credits that is only an estimate.
    pub estimated_credits: Money,
    pub purchase_returns_count: u32,
    pub needs_review_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aggregation {
    pub input: ComparisonInput,
    pub summary: AggregationSummary,
}

#[derive(Clone, Copy, Debug, Default)]
struct PurchaseTotals {
    with_credit: Money,
    credits: Money,
    without_credit: Money,
}

impl PurchaseTotals {
    fn add(&mut self, total: Money, credit: Credit) {
        match credit {
            Credit::OnTop(value) => {
                self.with_credit = self.with_credit + total;
                self.credits = self.credits + value;
            }
            Credit::WithinTotal(value) => {
                self.with_credit = self.with_credit + (total - value);
                self.credits = self.credits + value;
            }
            Credit::None => self.without_credit = self.without_credit + total,
        }
    }
}

/// `value − deduction`, never below zero, and the part that could not be deducted.
fn deduct(value: Money, deduction: Money) -> (Money, Money) {
    if deduction > value {
        (Money::ZERO, deduction - value)
    } else {
        (value - deduction, Money::ZERO)
    }
}

/// Builds the comparison input from the period's invoices.
///
/// - Sales (RN-04): an individual buyer is a final consumer; a CNPJ in `simples_customers`
///   pays IBS and CBS in the DAS, so it takes no credit; any other CNPJ is standard regime.
///   Returns reduce the sales of the period in which they happen. Exports are kept apart.
/// - Purchases (RN-05): standard-regime and hybrid suppliers give the CBS and IBS shown;
///   other Simples suppliers give only what they owe in the DAS; the rest gives nothing.
/// - Confidence (RN-10): a sale counts as classified when its regime comes from the invoice
///   itself (an individual) or from the accountant (a classified CNPJ).
///   The months without any sale go along, because they may be invoices nobody imported.
/// - Settings (RN-14): the accountant decides which CFOPs are sales and how to treat the
///   credit of invoices issued while CBS and IBS were being tested.
pub fn aggregate(
    company: &CompanyProfile,
    period: &Period,
    invoices: &PeriodInvoices,
    rules: &Rules,
    settings: &Settings,
) -> Result<Aggregation, CalcError> {
    let policy = CreditPolicy {
        test_period: settings.test_period_credit,
        simples_supplier_rate: settings.simples_supplier_credit_rate,
        rates: rules.cbs_ibs_rates(),
        total_rate: rules.total_rate()?,
    };
    let mut summary = AggregationSummary {
        needs_review_count: invoices.needs_review_count,
        ..AggregationSummary::default()
    };
    let mut to_individuals = Money::ZERO;
    let mut to_standard = Money::ZERO;
    let mut to_simples = Money::ZERO;
    let mut exports = Money::ZERO;
    let mut classified: u32 = 0;

    for sale in &invoices.sales {
        for (cfop, amount) in &sale.by_cfop {
            if !settings.sale_cfops.allows(cfop) {
                let excluded = summary
                    .excluded_revenue_by_cfop
                    .entry(cfop.clone())
                    .or_default();
                *excluded = *excluded + *amount;
            }
        }
        let Some(amount) = sale.counted(&settings.sale_cfops) else {
            continue;
        };
        amount.ensure_non_negative("sale.amount")?;
        if sale.is_export() {
            exports = exports + amount;
            summary.export_sales_count += 1;
            continue;
        }
        summary.sales_count += 1;
        if sale.by_cfop.is_empty() && settings.sale_cfops != SaleCfops::All {
            summary.sales_without_cfop_count += 1;
        }
        match &sale.buyer {
            Buyer::Individual => {
                to_individuals = to_individuals + amount;
                summary.sales_to_individuals_count += 1;
                classified += 1;
            }
            Buyer::Company { cnpj } if company.simples_customers.contains(cnpj) => {
                to_simples = to_simples + amount;
                summary.sales_to_simples_count += 1;
                classified += 1;
            }
            Buyer::Company { cnpj } => {
                to_standard = to_standard + amount;
                summary.sales_to_standard_regime_count += 1;
                if company.classified_customers.contains(cnpj) {
                    classified += 1;
                } else {
                    summary.assumed_standard_count += 1;
                }
            }
        }
    }

    // All sales are summed first, so the order of the invoices does not matter.
    for sale_return in &invoices.sale_returns {
        sale_return
            .amount
            .ensure_non_negative("sale_return.amount")?;
        summary.sale_returns_count += 1;
        let sales = match &sale_return.buyer {
            _ if sale_return.is_export() => &mut exports,
            Buyer::Individual => &mut to_individuals,
            Buyer::Company { cnpj } if company.simples_customers.contains(cnpj) => &mut to_simples,
            Buyer::Company { .. } => &mut to_standard,
        };
        let (rest, undeducted) = deduct(*sales, sale_return.amount);
        *sales = rest;
        summary.undeducted_sale_returns = summary.undeducted_sale_returns + undeducted;
    }

    let mut bought = PurchaseTotals::default();
    for purchase in &invoices.purchases {
        purchase.ensure_valid()?;
        let (credit, origin) = purchase.credit(&policy);
        bought.add(purchase.total, credit);
        if let Credit::OnTop(value) | Credit::WithinTotal(value) = credit {
            match origin {
                CreditOrigin::Shown => {}
                CreditOrigin::Converted => {
                    summary.converted_credits = summary.converted_credits + value;
                }
                CreditOrigin::Estimated => {
                    summary.estimated_credits = summary.estimated_credits + value;
                }
            }
        }
        match credit {
            Credit::OnTop(_) => summary.purchases_with_credit_count += 1,
            Credit::WithinTotal(_) => summary.purchases_with_simples_credit_count += 1,
            Credit::None => summary.purchases_without_credit_count += 1,
        }
        if credit == Credit::None && purchase.supplier_in_simples() {
            summary.simples_suppliers_without_tax_count += 1;
        }
        if purchase.supplier_crt == Some(CRT_STANDARD_REGIME) {
            if credit == Credit::None {
                summary.standard_suppliers_without_tax_count += 1;
            }
            if purchase.supplier_ibs_cbs_regime.is_some() {
                summary.pending_option_suppliers_count += 1;
            }
        }
    }
    let mut returned = PurchaseTotals::default();
    for purchase_return in &invoices.purchase_returns {
        purchase_return.ensure_valid()?;
        returned.add(
            purchase_return.total,
            purchase_return.returned_credit(&policy),
        );
        summary.purchase_returns_count += 1;
    }
    let (with_credit, _) = deduct(bought.with_credit, returned.with_credit);
    let (credits, _) = deduct(bought.credits, returned.credits);
    let (without_credit, _) = deduct(bought.without_credit, returned.without_credit);

    let classified_fraction = if summary.sales_count == 0 {
        Fraction::new(Decimal::ZERO)?
    } else {
        Fraction::new(Decimal::from(classified) / Decimal::from(summary.sales_count))?
    };

    Ok(Aggregation {
        input: ComparisonInput {
            period: period.length,
            empty_months: invoices.months_without_sales(&period.whole_months, &settings.sale_cfops),
            annex: company.annex,
            rbt12: company.rbt12,
            rbt12_source: company.rbt12_source,
            rbt12_empty_months: company.rbt12_empty_months.clone(),
            sales_to_individuals: to_individuals,
            sales_to_standard_regime: to_standard,
            sales_to_simples: to_simples,
            export_sales: exports,
            purchases_with_credit: with_credit,
            cbs_ibs_credits: credits,
            purchases_without_credit: without_credit,
            classified_fraction,
        },
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SaleCfop;
    use rust_decimal_macros::dec;
    use std::num::NonZeroU32;

    fn brl(v: Decimal) -> Money {
        Money::new(v)
    }

    fn company(cnpj: &str) -> Buyer {
        Buyer::Company { cnpj: cnpj.into() }
    }

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    fn sale(amount: Decimal, buyer: Buyer) -> Sale {
        Sale {
            month: january(),
            amount: brl(amount),
            buyer,
            by_cfop: Vec::new(),
            exported_service: false,
        }
    }

    /// An invoice to a consumer with items under several CFOPs.
    fn sale_by_cfop(items: &[(&str, Decimal)]) -> Sale {
        Sale {
            month: january(),
            amount: items.iter().map(|(_, amount)| brl(*amount)).sum(),
            buyer: Buyer::Individual,
            by_cfop: items
                .iter()
                .map(|(cfop, amount)| ((*cfop).to_owned(), brl(*amount)))
                .collect(),
            exported_service: false,
        }
    }

    fn rates(cbs: Decimal, ibs: Decimal) -> CbsIbsRates {
        CbsIbsRates {
            cbs: TaxRate::from_percent(cbs).expect("rate"),
            ibs: TaxRate::from_percent(ibs).expect("rate"),
        }
    }

    fn rules() -> Rules {
        let in_force = rates(dec!(10.4), dec!(0.1));
        Rules {
            version: "test".into(),
            effective_from: "2027-01-01".into(),
            cbs_rate: in_force.cbs,
            ibs_rate: in_force.ibs,
            revenue_sublimit: None,
            rate_reductions: BTreeMap::new(),
            brackets: Vec::new(),
        }
    }

    fn profile(simples: &[&str], classified: &[&str]) -> CompanyProfile {
        CompanyProfile {
            annex: Annex::I,
            rbt12: Money::ZERO,
            rbt12_source: Rbt12Source::Computed,
            rbt12_empty_months: Vec::new(),
            simples_customers: set(simples),
            classified_customers: set(classified),
        }
    }

    fn january() -> YearMonth {
        YearMonth::new(2027, 1).expect("valid month")
    }

    fn month() -> Period {
        Period {
            length: PeriodLength::Months(NonZeroU32::MIN),
            whole_months: vec![january()],
        }
    }

    fn only(cfops: &[&str]) -> Settings {
        Settings {
            sale_cfops: SaleCfops::Only(
                cfops
                    .iter()
                    .map(|c| SaleCfop::try_from((*c).to_owned()).expect("CFOP"))
                    .collect(),
            ),
            ..Settings::default()
        }
    }

    fn purchase(total: Decimal, crt: Option<i16>) -> Purchase {
        Purchase {
            total: brl(total),
            supplier_crt: crt,
            ..Purchase::default()
        }
    }

    fn run(invoices: &PeriodInvoices) -> Aggregation {
        run_with(invoices, &Settings::default())
    }

    fn run_with(invoices: &PeriodInvoices, settings: &Settings) -> Aggregation {
        aggregate(&profile(&[], &[]), &month(), invoices, &rules(), settings).expect("aggregates")
    }

    #[test]
    fn finds_the_months_without_a_sale_that_counts() {
        let march = january().next().next();
        let period = Period {
            length: PeriodLength::Months(NonZeroU32::MIN),
            whole_months: vec![january(), january().next(), march],
        };
        let invoices = PeriodInvoices {
            sales: vec![
                sale_by_cfop(&[("5102", dec!(100))]),
                Sale {
                    month: march,
                    ..sale_by_cfop(&[("5910", dec!(100))])
                },
            ],
            // A return is not a sale: February stays empty.
            sale_returns: vec![Sale {
                month: january().next(),
                ..sale(dec!(10), Buyer::Individual)
            }],
            ..PeriodInvoices::default()
        };
        let empty = |settings: &Settings| {
            aggregate(&profile(&[], &[]), &period, &invoices, &rules(), settings)
                .expect("aggregates")
                .input
                .empty_months
        };
        assert_eq!(empty(&Settings::default()), [january().next()]);
        // Under a CFOP list, March only has a bonus shipment.
        assert_eq!(empty(&only(&["5102"])), [january().next(), march]);
    }

    #[test]
    fn splits_sales_by_buyer() {
        let invoices = PeriodInvoices {
            sales: vec![
                sale(dec!(100), Buyer::Individual),
                sale(dec!(200), company("11111111000191")),
                sale(dec!(300), company("22222222000191")),
                sale(dec!(400), company("33333333000191")),
            ],
            ..PeriodInvoices::default()
        };
        let company = profile(&["22222222000191"], &["22222222000191", "33333333000191"]);

        let agg = aggregate(
            &company,
            &month(),
            &invoices,
            &rules(),
            &Settings::default(),
        )
        .expect("aggregates");

        assert_eq!(agg.input.sales_to_individuals, brl(dec!(100)));
        assert_eq!(agg.input.sales_to_simples, brl(dec!(300)));
        assert_eq!(agg.input.sales_to_standard_regime, brl(dec!(600)));
        assert_eq!(agg.summary.assumed_standard_count, 1);
        // Individual + simples + classified standard = 3 of 4.
        assert_eq!(agg.input.classified_fraction.value(), dec!(0.75));
    }

    #[test]
    fn credit_follows_the_supplier_regime() {
        let shown = |crt, regime| Purchase {
            cbs: brl(dec!(104)),
            ibs: brl(dec!(1)),
            supplier_ibs_cbs_regime: regime,
            ..purchase(dec!(1000), crt)
        };
        let simples = |crt, ibs| Purchase {
            simples_cbs: brl(dec!(6.13)),
            simples_ibs: brl(ibs),
            ..purchase(dec!(1000), crt)
        };
        // (purchase, with credit, credits, without credit)
        let cases = [
            (shown(Some(3), None), dec!(1000), dec!(105), dec!(0)),
            // Hybrid suppliers, below and above the sublimit.
            (shown(Some(1), Some(1)), dec!(1000), dec!(105), dec!(0)),
            (shown(Some(2), Some(1)), dec!(1000), dec!(105), dec!(0)),
            // Pure Simples: the credit is already inside the price.
            (
                simples(Some(1), dec!(0.07)),
                dec!(993.80),
                dec!(6.20),
                dec!(0),
            ),
            (simples(Some(2), dec!(0)), dec!(993.87), dec!(6.13), dec!(0)),
            // MEI, unknown supplier, and a Simples invoice with no tax group.
            (shown(Some(4), None), dec!(0), dec!(0), dec!(1000)),
            (shown(None, None), dec!(0), dec!(0), dec!(1000)),
            (shown(Some(1), None), dec!(0), dec!(0), dec!(1000)),
            // Standard regime, zero-rated.
            (purchase(dec!(1000), Some(3)), dec!(0), dec!(0), dec!(1000)),
        ];
        for (bought, with_credit, credits, without_credit) in cases {
            let agg = run(&PeriodInvoices {
                purchases: vec![bought.clone()],
                ..PeriodInvoices::default()
            });
            assert_eq!(
                agg.input.purchases_with_credit,
                brl(with_credit),
                "{bought:?}"
            );
            assert_eq!(agg.input.cbs_ibs_credits, brl(credits), "{bought:?}");
            assert_eq!(
                agg.input.purchases_without_credit,
                brl(without_credit),
                "{bought:?}"
            );
        }
    }

    #[test]
    fn returns_reduce_sales_and_purchases() {
        let bought = Purchase {
            cbs: brl(dec!(104)),
            ibs: brl(dec!(1)),
            ..purchase(dec!(1000), Some(3))
        };
        // Issued by the company itself, whose CRT is 1.
        let returned = Purchase {
            cbs: brl(dec!(10.40)),
            ibs: brl(dec!(0.10)),
            ..purchase(dec!(100), Some(1))
        };
        let agg = run(&PeriodInvoices {
            sales: vec![
                sale(dec!(500), Buyer::Individual),
                sale(dec!(300), company("11111111000191")),
            ],
            sale_returns: vec![
                sale(dec!(50), Buyer::Individual),
                sale(dec!(400), company("11111111000191")),
            ],
            purchases: vec![bought],
            purchase_returns: vec![returned],
            needs_review_count: 2,
        });

        assert_eq!(agg.input.sales_to_individuals, brl(dec!(450)));
        assert_eq!(agg.input.sales_to_standard_regime, Money::ZERO);
        assert_eq!(agg.summary.undeducted_sale_returns, brl(dec!(100)));
        assert_eq!(agg.input.purchases_with_credit, brl(dec!(900)));
        assert_eq!(agg.input.cbs_ibs_credits, brl(dec!(94.50)));
        assert_eq!(agg.summary.needs_review_count, 2);
    }

    #[test]
    fn exports_are_kept_apart() {
        let invoices = PeriodInvoices {
            sales: vec![
                sale_by_cfop(&[("5102", dec!(500))]),
                sale_by_cfop(&[("7102", dec!(900))]),
                sale_by_cfop(&[("7102", dec!(200)), ("7949", dec!(40))]),
            ],
            sale_returns: vec![
                sale_by_cfop(&[("1202", dec!(50))]),
                sale_by_cfop(&[("3202", dec!(100))]),
            ],
            ..PeriodInvoices::default()
        };
        let agg = run(&invoices);
        assert_eq!(agg.input.sales_to_individuals, brl(dec!(450)));
        assert_eq!(agg.input.export_sales, brl(dec!(1040)));
        assert_eq!(agg.summary.sales_count, 1);
        assert_eq!(agg.summary.export_sales_count, 2);
        assert_eq!(agg.input.classified_fraction, Fraction::ONE);
        // The domestic RBT12 does not have them, but the month was not empty.
        assert_eq!(invoices.net_revenue(&SaleCfops::All), (brl(dec!(450)), 2));
        let only_exports = PeriodInvoices {
            sales: vec![sale_by_cfop(&[("7102", dec!(900))])],
            ..PeriodInvoices::default()
        };
        assert!(run(&only_exports).input.empty_months.is_empty());

        // The CFOP setting applies to them like to any other sale.
        let agg = run_with(&invoices, &only(&["5102", "7102"]));
        assert_eq!(agg.input.export_sales, brl(dec!(1000)));
        assert_eq!(
            agg.summary.excluded_revenue_by_cfop,
            BTreeMap::from([("7949".to_owned(), brl(dec!(40)))])
        );
    }

    #[test]
    fn an_exported_service_is_an_export_without_a_cfop() {
        let agg = run(&PeriodInvoices {
            sales: vec![
                sale(dec!(300), Buyer::Individual),
                Sale {
                    exported_service: true,
                    ..sale(dec!(700), Buyer::Individual)
                },
            ],
            ..PeriodInvoices::default()
        });
        assert_eq!(agg.input.sales_to_individuals, brl(dec!(300)));
        assert_eq!(agg.input.export_sales, brl(dec!(700)));
    }

    #[test]
    fn counts_simples_suppliers_that_do_not_show_the_tax_in_the_das() {
        let agg = run(&PeriodInvoices {
            purchases: vec![
                purchase(dec!(10), Some(1)),
                purchase(dec!(10), Some(2)),
                // MEI gives no credit anyway.
                purchase(dec!(10), Some(4)),
                Purchase {
                    simples_cbs: brl(dec!(0.09)),
                    ..purchase(dec!(10), Some(1))
                },
            ],
            ..PeriodInvoices::default()
        });
        assert_eq!(agg.summary.simples_suppliers_without_tax_count, 2);
        assert_eq!(agg.summary.standard_suppliers_without_tax_count, 0);
    }

    /// The ISS is not part of the CBS and IBS base.
    #[test]
    fn estimated_credit_of_a_service_leaves_out_the_iss() {
        let service = Purchase {
            net_amount: brl(dec!(1000)),
            iss: brl(dec!(50)),
            test_rates: Some(rates(dec!(0.9), dec!(0.1))),
            ..purchase(dec!(1000), Some(3))
        };
        let agg = run_with(
            &PeriodInvoices {
                purchases: vec![service],
                ..PeriodInvoices::default()
            },
            &Settings {
                test_period_credit: TestPeriodCredit::ConvertAndEstimate,
                ..Settings::default()
            },
        );
        // (1,000 - 50) x 10.5%
        assert_eq!(agg.input.cbs_ibs_credits, brl(dec!(99.75)));
    }

    #[test]
    fn flags_doubtful_standard_suppliers() {
        let agg = run(&PeriodInvoices {
            purchases: vec![Purchase {
                supplier_ibs_cbs_regime: Some(2),
                ..purchase(dec!(10), Some(3))
            }],
            ..PeriodInvoices::default()
        });
        assert_eq!(agg.summary.standard_suppliers_without_tax_count, 1);
        assert_eq!(agg.summary.pending_option_suppliers_count, 1);
    }

    #[test]
    fn no_sales_gives_zero_confidence_fraction() {
        let agg = run(&PeriodInvoices::default());
        assert_eq!(agg.input.classified_fraction.value(), dec!(0));
    }

    #[test]
    fn simples_credit_above_invoice_total_is_rejected() {
        let invoices = PeriodInvoices {
            purchases: vec![Purchase {
                simples_cbs: brl(dec!(20)),
                ..purchase(dec!(10), Some(1))
            }],
            ..PeriodInvoices::default()
        };
        let error = aggregate(
            &profile(&[], &[]),
            &month(),
            &invoices,
            &rules(),
            &Settings::default(),
        )
        .expect_err("rejected");
        assert_eq!(error.code(), "NEGATIVE_VALUE");
    }

    #[test]
    fn cfop_setting_leaves_out_shipments_and_bonus_items() {
        let invoices = PeriodInvoices {
            sales: vec![
                sale_by_cfop(&[("5102", dec!(100))]),
                // A sale with a bonus item, and a pure shipment.
                sale_by_cfop(&[("5102", dec!(80)), ("5910", dec!(20))]),
                sale_by_cfop(&[("5915", dec!(500))]),
                // CFOP unknown: counted, and reported.
                sale(dec!(7), Buyer::Individual),
            ],
            sale_returns: vec![sale(dec!(30), Buyer::Individual)],
            ..PeriodInvoices::default()
        };

        let all = run(&invoices);
        assert_eq!(all.input.sales_to_individuals, brl(dec!(677)));
        assert!(all.summary.excluded_revenue_by_cfop.is_empty());
        assert_eq!(all.summary.sales_without_cfop_count, 0);
        assert_eq!(
            invoices.net_revenue(&SaleCfops::All),
            (brl(dec!(677)), 5),
            "RBT12 uses the same revenue"
        );

        let settings = only(&["5102", "6102"]);
        let filtered = run_with(&invoices, &settings);
        assert_eq!(filtered.input.sales_to_individuals, brl(dec!(157)));
        assert_eq!(filtered.summary.sales_count, 3);
        assert_eq!(filtered.summary.sales_without_cfop_count, 1);
        assert_eq!(
            filtered.summary.excluded_revenue_by_cfop,
            BTreeMap::from([
                ("5910".to_owned(), brl(dec!(20))),
                ("5915".to_owned(), brl(dec!(500))),
            ])
        );
        assert_eq!(
            invoices.net_revenue(&settings.sale_cfops),
            (brl(dec!(157)), 4)
        );
    }

    /// Purchase of R$ 1,000 issued during the test, with the test amounts.
    fn test_period_purchase(crt: i16, cbs: Decimal, ibs: Decimal) -> Purchase {
        Purchase {
            cbs: brl(cbs),
            ibs: brl(ibs),
            test_rates: Some(rates(dec!(0.9), dec!(0.1))),
            cbs_ibs_informed: !cbs.is_zero(),
            net_amount: brl(dec!(1000)),
            icms: brl(dec!(180)),
            pis: brl(dec!(16.50)),
            cofins: brl(dec!(76)),
            ..purchase(dec!(1000), Some(crt))
        }
    }

    #[test]
    fn test_period_credit_follows_the_setting() {
        use TestPeriodCredit::{AsShown, Convert, ConvertAndEstimate};
        let shown = test_period_purchase(3, dec!(6.55), dec!(0.73));
        let silent = test_period_purchase(3, dec!(0), dec!(0));
        let zero_rated = Purchase {
            cbs_ibs_informed: true,
            ..silent.clone()
        };
        // Issued during the test but already at full rates.
        let full_rates = test_period_purchase(3, dec!(75.66), dec!(0.73));
        let simples = test_period_purchase(1, dec!(0), dec!(0));
        let mei = test_period_purchase(4, dec!(0), dec!(0));
        // 6.55 × 10.4 ÷ 0.9 = 75.69 and the IBS rate does not change.
        // 727.50 × 10.5% = 76.39. 1,000 × 2% = 20.
        let cases = [
            (&shown, AsShown, dec!(7.28), dec!(0), dec!(0)),
            (&shown, Convert, dec!(76.42), dec!(76.42), dec!(0)),
            (
                &shown,
                ConvertAndEstimate,
                dec!(76.42),
                dec!(76.42),
                dec!(0),
            ),
            (&silent, Convert, dec!(0), dec!(0), dec!(0)),
            (
                &silent,
                ConvertAndEstimate,
                dec!(76.39),
                dec!(0),
                dec!(76.39),
            ),
            (&zero_rated, ConvertAndEstimate, dec!(0), dec!(0), dec!(0)),
            (&full_rates, Convert, dec!(76.39), dec!(0), dec!(0)),
            (&simples, Convert, dec!(0), dec!(0), dec!(0)),
            (&simples, ConvertAndEstimate, dec!(20), dec!(0), dec!(20)),
            (&mei, ConvertAndEstimate, dec!(0), dec!(0), dec!(0)),
        ];
        for (bought, method, credits, converted, estimated) in cases {
            let agg = run_with(
                &PeriodInvoices {
                    purchases: vec![bought.clone()],
                    ..PeriodInvoices::default()
                },
                &Settings {
                    test_period_credit: method,
                    simples_supplier_credit_rate: TaxRate::from_percent(dec!(2)).expect("rate"),
                    ..Settings::default()
                },
            );
            let context = format!("{method:?} {bought:?}");
            assert_eq!(agg.input.cbs_ibs_credits, brl(credits), "{context}");
            assert_eq!(agg.summary.converted_credits, brl(converted), "{context}");
            assert_eq!(agg.summary.estimated_credits, brl(estimated), "{context}");
        }
    }

    #[test]
    fn collected_taxes_are_never_converted_or_estimated() {
        let bought = Purchase {
            test_rates: None,
            ..test_period_purchase(3, dec!(0), dec!(0))
        };
        let agg = run_with(
            &PeriodInvoices {
                purchases: vec![bought],
                ..PeriodInvoices::default()
            },
            &Settings {
                test_period_credit: TestPeriodCredit::ConvertAndEstimate,
                ..Settings::default()
            },
        );
        assert_eq!(agg.input.cbs_ibs_credits, Money::ZERO);
        assert_eq!(agg.summary.standard_suppliers_without_tax_count, 1);
    }
}
