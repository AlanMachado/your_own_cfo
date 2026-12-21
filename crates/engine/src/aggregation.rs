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

/// CRT ("Código de Regime Tributário") 3 = standard regime. Only these suppliers give credit (RN-05).
pub const CRT_STANDARD_REGIME: i16 = 3;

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
    /// Invoice total, what the customer pays.
    pub total: Money,
    pub buyer: Buyer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Purchase {
    /// Invoice total, including the CBS and IBS shown on it.
    pub total: Money,
    pub cbs: Money,
    pub ibs: Money,
    /// Supplier's CRT; `None` when the invoice does not carry one (e.g. NFS-e).
    pub issuer_crt: Option<i16>,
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
    pub purchases_with_credit_count: u32,
    pub purchases_without_credit_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aggregation {
    pub input: ComparisonInput,
    pub summary: AggregationSummary,
}

/// Builds the comparison input from the period's invoices.
///
/// - Sales (RN-04): an individual buyer is a final consumer; a CNPJ in `simples_customers`
///   pays IBS and CBS in the DAS, so it takes no credit; any other CNPJ is standard regime.
/// - Purchases (RN-05): from a CRT 3 supplier, the CBS and IBS shown are credit and the rest
///   is the purchase amount; from anyone else the whole total is a purchase without credit.
/// - Confidence (RN-10): a sale counts as classified when its regime comes from the invoice
///   itself (an individual) or from the accountant (a classified CNPJ).
pub fn aggregate(
    annex: Annex,
    rbt12: Money,
    sales: &[Sale],
    purchases: &[Purchase],
    simples_customers: &HashSet<String>,
    classified_customers: &HashSet<String>,
) -> Result<Aggregation, CalcError> {
    let mut summary = AggregationSummary::default();
    let mut to_individuals = Money::default();
    let mut to_standard = Money::default();
    let mut to_simples = Money::default();
    let mut classified: u32 = 0;

    for sale in sales {
        sale.total.ensure_non_negative("sale.total")?;
        summary.sales_count += 1;
        match &sale.buyer {
            Buyer::Individual => {
                to_individuals = to_individuals + sale.total;
                summary.sales_to_individuals_count += 1;
                classified += 1;
            }
            Buyer::Company { cnpj } if simples_customers.contains(cnpj) => {
                to_simples = to_simples + sale.total;
                summary.sales_to_simples_count += 1;
                classified += 1;
            }
            Buyer::Company { cnpj } => {
                to_standard = to_standard + sale.total;
                summary.sales_to_standard_regime_count += 1;
                if classified_customers.contains(cnpj) {
                    classified += 1;
                } else {
                    summary.assumed_standard_count += 1;
                }
            }
        }
    }

    let mut with_credit = Money::default();
    let mut credits = Money::default();
    let mut without_credit = Money::default();
    for purchase in purchases {
        purchase.total.ensure_non_negative("purchase.total")?;
        if purchase.issuer_crt == Some(CRT_STANDARD_REGIME) {
            let shown = purchase.cbs + purchase.ibs;
            shown.ensure_non_negative("purchase.cbs_ibs")?;
            (purchase.total - shown).ensure_non_negative("purchase.total_minus_cbs_ibs")?;
            with_credit = with_credit + (purchase.total - shown);
            credits = credits + shown;
            summary.purchases_with_credit_count += 1;
        } else {
            without_credit = without_credit + purchase.total;
            summary.purchases_without_credit_count += 1;
        }
    }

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

    fn sale(total: Decimal, buyer: Buyer) -> Sale {
        Sale {
            total: brl(total),
            buyer,
        }
    }

    #[test]
    fn splits_sales_by_buyer() {
        let sales = [
            sale(dec!(100), Buyer::Individual),
            sale(dec!(200), company("11111111000191")),
            sale(dec!(300), company("22222222000191")),
            sale(dec!(400), company("33333333000191")),
        ];
        let simples = set(&["22222222000191"]);
        let classified = set(&["22222222000191", "33333333000191"]);

        let agg = aggregate(Annex::I, brl(dec!(0)), &sales, &[], &simples, &classified)
            .expect("aggregates");

        assert_eq!(agg.input.sales_to_individuals, brl(dec!(100)));
        assert_eq!(agg.input.sales_to_simples, brl(dec!(300)));
        assert_eq!(agg.input.sales_to_standard_regime, brl(dec!(600)));
        assert_eq!(agg.summary.assumed_standard_count, 1);
        // Individual + simples + classified standard = 3 of 4.
        assert_eq!(agg.input.classified_fraction.value(), dec!(0.75));
    }

    #[test]
    fn only_standard_regime_suppliers_give_credit() {
        let purchases = [
            Purchase {
                total: brl(dec!(6630)),
                cbs: brl(dec!(624)),
                ibs: brl(dec!(6)),
                issuer_crt: Some(3),
            },
            Purchase {
                total: brl(dec!(500)),
                cbs: brl(dec!(10)),
                ibs: brl(dec!(0)),
                issuer_crt: Some(1),
            },
            Purchase {
                total: brl(dec!(200)),
                cbs: brl(dec!(0)),
                ibs: brl(dec!(0)),
                issuer_crt: None,
            },
        ];
        let sales = [sale(dec!(1), Buyer::Individual)];

        let agg = aggregate(
            Annex::I,
            brl(dec!(0)),
            &sales,
            &purchases,
            &set(&[]),
            &set(&[]),
        )
        .expect("aggregates");

        assert_eq!(agg.input.purchases_with_credit, brl(dec!(6000)));
        assert_eq!(agg.input.cbs_ibs_credits, brl(dec!(630)));
        assert_eq!(agg.input.purchases_without_credit, brl(dec!(700)));
        assert_eq!(agg.summary.purchases_with_credit_count, 1);
        assert_eq!(agg.summary.purchases_without_credit_count, 2);
    }

    #[test]
    fn no_sales_gives_zero_confidence_fraction() {
        let agg =
            aggregate(Annex::I, brl(dec!(0)), &[], &[], &set(&[]), &set(&[])).expect("aggregates");
        assert_eq!(agg.input.classified_fraction.value(), dec!(0));
    }

    #[test]
    fn credit_above_invoice_total_is_rejected() {
        let purchases = [Purchase {
            total: brl(dec!(10)),
            cbs: brl(dec!(20)),
            ibs: brl(dec!(0)),
            issuer_crt: Some(3),
        }];
        let error = aggregate(
            Annex::I,
            brl(dec!(0)),
            &[],
            &purchases,
            &set(&[]),
            &set(&[]),
        )
        .expect_err("rejected");
        assert_eq!(error.code(), "NEGATIVE_VALUE");
    }
}
