//! Turns a period's invoices into the comparison input (RN-04, RN-05, RN-10).
//!
//! Pure: the caller loads the invoices (already without cancelled ones) and the
//! accountant's customer classification, and passes them in.

use std::collections::HashSet;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::comparison::ComparisonInput;
use crate::error::CalcError;
use crate::rules::Annex;
use crate::values::{Fraction, Money};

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
    /// Gross revenue of the invoice.
    pub amount: Money,
    pub buyer: Buyer,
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
    /// Supplier's CRT; `None` when unknown (e.g. NFS-e, or an entry issued by the company).
    pub supplier_crt: Option<i16>,
    /// Supplier's `tpRegimeIBSCBS`.
    pub supplier_ibs_cbs_regime: Option<i16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Credit {
    /// Charged on top of the invoice total.
    OnTop(Money),
    /// Limited to what a Simples supplier owes; embedded in the invoice total.
    WithinTotal(Money),
    None,
}

impl Purchase {
    /// Credit of a purchase (RN-05): what the supplier's own regime allows.
    fn credit(&self) -> Credit {
        let hybrid = self.supplier_ibs_cbs_regime == Some(REGIME_HYBRID);
        match self.supplier_crt {
            Some(CRT_STANDARD_REGIME) => self.shown_credit(),
            Some(CRT_SIMPLES | CRT_SIMPLES_ABOVE_SUBLIMIT) if hybrid => self.shown_credit(),
            Some(CRT_SIMPLES | CRT_SIMPLES_ABOVE_SUBLIMIT) => self.simples_credit(),
            _ => Credit::None,
        }
    }

    /// Credit to reverse when a purchase is returned. The company itself may issue the
    /// return, so the issuer's CRT says nothing about the supplier; the tax groups do,
    /// because they mirror the original invoice.
    fn returned_credit(&self) -> Credit {
        match self.simples_credit() {
            Credit::None => self.shown_credit(),
            credit => credit,
        }
    }

    fn shown_credit(&self) -> Credit {
        let shown = self.cbs + self.ibs;
        if shown.is_zero() {
            Credit::None
        } else {
            Credit::OnTop(shown)
        }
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

/// How each part of the comparison input came out of the invoices, for the screen and
/// the report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AggregationSummary {
    pub sales_count: u32,
    pub sales_to_individuals_count: u32,
    pub sales_to_standard_regime_count: u32,
    pub sales_to_simples_count: u32,
    /// CNPJ sales counted as standard regime only because nobody classified the customer.
    pub assumed_standard_count: u32,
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
    /// CRT 3 suppliers with a pending Simples option: their credit may change.
    pub pending_option_suppliers_count: u32,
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
///   Returns reduce the sales of the period in which they happen.
/// - Purchases (RN-05): standard-regime and hybrid suppliers give the CBS and IBS shown;
///   other Simples suppliers give only what they owe in the DAS; the rest gives nothing.
/// - Confidence (RN-10): a sale counts as classified when its regime comes from the invoice
///   itself (an individual) or from the accountant (a classified CNPJ).
pub fn aggregate(
    annex: Annex,
    rbt12: Money,
    invoices: &PeriodInvoices,
    simples_customers: &HashSet<String>,
    classified_customers: &HashSet<String>,
) -> Result<Aggregation, CalcError> {
    let mut summary = AggregationSummary {
        needs_review_count: invoices.needs_review_count,
        ..AggregationSummary::default()
    };
    let mut to_individuals = Money::ZERO;
    let mut to_standard = Money::ZERO;
    let mut to_simples = Money::ZERO;
    let mut classified: u32 = 0;

    for sale in &invoices.sales {
        sale.amount.ensure_non_negative("sale.amount")?;
        summary.sales_count += 1;
        match &sale.buyer {
            Buyer::Individual => {
                to_individuals = to_individuals + sale.amount;
                summary.sales_to_individuals_count += 1;
                classified += 1;
            }
            Buyer::Company { cnpj } if simples_customers.contains(cnpj) => {
                to_simples = to_simples + sale.amount;
                summary.sales_to_simples_count += 1;
                classified += 1;
            }
            Buyer::Company { cnpj } => {
                to_standard = to_standard + sale.amount;
                summary.sales_to_standard_regime_count += 1;
                if classified_customers.contains(cnpj) {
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
            Buyer::Individual => &mut to_individuals,
            Buyer::Company { cnpj } if simples_customers.contains(cnpj) => &mut to_simples,
            Buyer::Company { .. } => &mut to_standard,
        };
        let (rest, undeducted) = deduct(*sales, sale_return.amount);
        *sales = rest;
        summary.undeducted_sale_returns = summary.undeducted_sale_returns + undeducted;
    }

    let mut bought = PurchaseTotals::default();
    for purchase in &invoices.purchases {
        purchase.ensure_valid()?;
        let credit = purchase.credit();
        bought.add(purchase.total, credit);
        match credit {
            Credit::OnTop(_) => summary.purchases_with_credit_count += 1,
            Credit::WithinTotal(_) => summary.purchases_with_simples_credit_count += 1,
            Credit::None => summary.purchases_without_credit_count += 1,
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
        returned.add(purchase_return.total, purchase_return.returned_credit());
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
            annex,
            rbt12,
            sales_to_individuals: to_individuals,
            sales_to_standard_regime: to_standard,
            sales_to_simples: to_simples,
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
    use rust_decimal_macros::dec;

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
            amount: brl(amount),
            buyer,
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
        aggregate(Annex::I, Money::ZERO, invoices, &set(&[]), &set(&[])).expect("aggregates")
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
        let simples = set(&["22222222000191"]);
        let classified = set(&["22222222000191", "33333333000191"]);

        let agg =
            aggregate(Annex::I, Money::ZERO, &invoices, &simples, &classified).expect("aggregates");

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
        let error = aggregate(Annex::I, Money::ZERO, &invoices, &set(&[]), &set(&[]))
            .expect_err("rejected");
        assert_eq!(error.code(), "NEGATIVE_VALUE");
    }
}
