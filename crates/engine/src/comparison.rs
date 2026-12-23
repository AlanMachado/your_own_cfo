//! Simples "puro" (pure) × Simples "híbrido" (hybrid) comparison (RN-06 to RN-10, RN-15).
//!
//! For each regime and scenario, the comparison holds constant what the customer sees
//! and measures how much is left for the company (RN-08):
//! - final consumer: the total price paid is the same in both regimes;
//! - B2B (customer in the standard regime): the customer's net cost (price − credit) is the same.
//!
//! The result for the actual sales mix is linear in the B2B share `s`, because purchases
//! enter in full in both scenarios:
//! `result(s) = s × result_B2B + (1 − s) × result_consumer`.

use std::num::NonZeroU32;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::CalcError;
use crate::rules::{Annex, Rules};
use crate::settings::{HybridBase, Settings};
use crate::simples::effective_rate;
use crate::trace::{CalcStep, Trace};
use crate::values::{Fraction, Money};

/// How a Simples Nacional company pays IBS and CBS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SimplesRegime {
    /// IBS and CBS inside the DAS ("Simples puro").
    Pure,
    /// IBS and CBS under the standard regime, the rest in the DAS ("Simples híbrido").
    Hybrid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scenario {
    /// Buyer that takes no credit: an individual, or a company paying IBS and CBS in the DAS.
    FinalConsumer,
    /// Buyer in the standard regime, which takes the credit shown on the invoice.
    B2bStandardRegime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confidence {
    High,
    Medium,
    Low,
}

/// Length of the period the invoices cover, to bring a gain to a full year.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PeriodLength {
    /// Whole calendar months.
    Months(NonZeroU32),
    Days(NonZeroU32),
}

impl PeriodLength {
    fn annualize(self, amount: Money) -> Money {
        match self {
            PeriodLength::Months(months) => amount.prorated(12, months),
            PeriodLength::Days(days) => amount.prorated(365, days),
        }
    }

    fn formula(self, amount: Money) -> String {
        match self {
            PeriodLength::Months(months) => format!("{amount} × 12 ÷ {months}"),
            PeriodLength::Days(days) => format!("{amount} × 365 ÷ {days}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComparisonInput {
    pub period: PeriodLength,
    pub annex: Annex,
    pub rbt12: Money,
    /// Sales to individuals (CPF, or NFC-e without a recipient).
    pub sales_to_individuals: Money,
    /// Sales to standard-regime companies, which take the credit.
    pub sales_to_standard_regime: Money,
    /// Sales to companies paying IBS and CBS in the DAS: they take no credit,
    /// so they count as final consumers.
    pub sales_to_simples: Money,
    /// Purchases from standard-regime suppliers, excluding the taxes shown on the invoice.
    pub purchases_with_credit: Money,
    /// CBS and IBS shown on those purchases (credit under the hybrid regime).
    pub cbs_ibs_credits: Money,
    /// Purchases that generate no credit, at the total amount paid.
    pub purchases_without_credit: Money,
    /// Share of invoices classified from invoice data, with no assumption (RN-10).
    pub classified_fraction: Fraction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegimeResult {
    pub regime: SimplesRegime,
    pub scenario: Scenario,
    /// Transaction amount excluding IBS and CBS charged on top.
    pub base: Money,
    /// Everything the company receives from the customer, including taxes shown on the invoice.
    pub received: Money,
    pub das: Money,
    /// Negative when credits exceed debits (credit balance).
    pub cbs_ibs_payable: Money,
    /// Credit the customer can take with the invoice.
    pub credit_passed_on: Money,
    /// Received − DAS − CBS/IBS payable − purchases paid.
    pub net_result: Money,
}

/// Why the comparison recommends what it recommends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RecommendationReason {
    HybridEarnsMore,
    PureEarnsAtLeastAsMuch,
    /// The hybrid regime earns more, but less than the accountant's minimum (RN-15).
    GainBelowMinimum,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    /// 2 regimes × 2 scenarios, calculated with the period's total sales.
    pub results: Vec<RegimeResult>,
    /// `s`: sales to standard-regime companies ÷ total sales.
    pub b2b_share: Fraction,
    /// `s*`: above it the hybrid regime is better. `None` when the hybrid never pays off.
    pub break_even: Option<Fraction>,
    /// Result of each regime with the actual sales mix.
    pub pure_result: Money,
    pub hybrid_result: Money,
    /// `hybrid − pure` over a full year (RN-15). Negative when the pure regime earns more.
    pub annual_gain: Money,
    pub recommendation: SimplesRegime,
    pub recommendation_reason: RecommendationReason,
    pub confidence: Confidence,
    pub trace: Vec<CalcStep>,
}

impl Comparison {
    pub fn result(&self, regime: SimplesRegime, scenario: Scenario) -> Option<Money> {
        self.results
            .iter()
            .find(|r| r.regime == regime && r.scenario == scenario)
            .map(|r| r.net_result)
    }

    /// `hybrid − pure` with the actual sales mix.
    pub fn hybrid_gain(&self) -> Money {
        self.hybrid_result - self.pure_result
    }
}

pub fn compare(
    input: &ComparisonInput,
    rules: &Rules,
    settings: &Settings,
) -> Result<Comparison, CalcError> {
    for (value, field) in [
        (input.rbt12, "rbt12"),
        (input.sales_to_individuals, "sales_to_individuals"),
        (input.sales_to_standard_regime, "sales_to_standard_regime"),
        (input.sales_to_simples, "sales_to_simples"),
        (input.purchases_with_credit, "purchases_with_credit"),
        (input.cbs_ibs_credits, "cbs_ibs_credits"),
        (input.purchases_without_credit, "purchases_without_credit"),
    ] {
        value.ensure_non_negative(field)?;
    }

    let sales =
        input.sales_to_individuals + input.sales_to_standard_regime + input.sales_to_simples;
    if sales.is_zero() {
        return Err(CalcError::NoSales);
    }

    let mut t = Trace::default();
    let eff = effective_rate(rules, input.annex, input.rbt12)?;
    let rate = eff.rate;
    let p = eff.apportionment.cbs_ibs()?;
    let total_rate = rules.total_rate()?;
    // Part of the operation that CBS and IBS apply to under the hybrid regime (RN-14).
    let taxed_share = match settings.hybrid_base {
        HybridBase::FullAmount => None,
        HybridBase::ExcludingIcmsIss => {
            let icms_iss = eff
                .apportionment
                .icms_iss
                .ok_or(CalcError::MissingIcmsIssShare {
                    annex: input.annex,
                    bracket: eff.bracket,
                })?;
            Some((
                Fraction::new((rate * icms_iss).value())?.complement(),
                format!("(1 − {rate} × {icms_iss})"),
            ))
        }
    };
    // The rate CBS and IBS represent over the whole operation, and how to show it.
    let (on_top_rate, on_top_text) = match &taxed_share {
        None => (total_rate, total_rate.to_string()),
        Some((share, text)) => (total_rate * *share, format!("{total_rate} × {text}")),
    };
    let purchases_paid =
        input.purchases_with_credit + input.cbs_ibs_credits + input.purchases_without_credit;

    // RN-06: pure regime. Same in both scenarios.
    let das_pure = t.record(
        "RN-06",
        "DAS no Simples puro",
        format!("{sales} × {rate}"),
        (sales * rate).rounded(),
    );
    let cbs_credit = (sales * rate * eff.apportionment.cbs).rounded();
    let ibs_credit = (sales * rate * eff.apportionment.ibs).rounded();
    let credit_pure = t.record(
        "RN-06",
        "Crédito entregue ao cliente no Simples puro (CBS + IBS dentro do DAS)",
        format!(
            "{sales} × {rate} × {} + {sales} × {rate} × {}",
            eff.apportionment.cbs, eff.apportionment.ibs
        ),
        cbs_credit + ibs_credit,
    );
    let pure_total = t.record(
        "RN-08",
        "Resultado no Simples puro",
        format!("{sales} − {das_pure} − {purchases_paid}"),
        sales - das_pure - purchases_paid,
    );
    let pure = |scenario| RegimeResult {
        regime: SimplesRegime::Pure,
        scenario,
        base: sales,
        received: sales,
        das: das_pure,
        cbs_ibs_payable: Money::ZERO,
        credit_passed_on: credit_pure,
        net_result: pure_total,
    };

    // RN-07 + RN-08: hybrid selling to final consumers, same total price.
    let base_fc = t.record(
        "RN-08",
        "Híbrido, consumidor final: base mantendo o preço total",
        format!("{sales} ÷ (1 + {on_top_text})"),
        sales.excluding_tax_on_top(on_top_rate).rounded(),
    );
    let tax_fc = sales - base_fc;
    let das_fc = t.record(
        "RN-07",
        "Híbrido, consumidor final: DAS sem a fatia de CBS e IBS",
        format!("{base_fc} × {rate} × (1 − {p})"),
        (base_fc * rate * p.complement()).rounded(),
    );
    let payable_fc = t.record(
        "RN-07",
        "Híbrido, consumidor final: CBS e IBS a pagar",
        format!("{tax_fc} − {}", input.cbs_ibs_credits),
        tax_fc - input.cbs_ibs_credits,
    );
    let hybrid_fc = RegimeResult {
        regime: SimplesRegime::Hybrid,
        scenario: Scenario::FinalConsumer,
        base: base_fc,
        received: sales,
        das: das_fc,
        cbs_ibs_payable: payable_fc,
        credit_passed_on: Money::ZERO,
        net_result: t.record(
            "RN-08",
            "Híbrido, consumidor final: resultado",
            format!("{sales} − {das_fc} − {payable_fc} − {purchases_paid}"),
            sales - das_fc - payable_fc - purchases_paid,
        ),
    };

    // RN-07 + RN-08: hybrid selling to standard-regime companies, same customer net cost.
    let base_b2b = t.record(
        "RN-08",
        "Híbrido, B2B: base mantendo o custo líquido do cliente",
        format!("{sales} − {credit_pure}"),
        sales - credit_pure,
    );
    let tax_b2b = t.record(
        "RN-07",
        "Híbrido, B2B: CBS e IBS destacados (crédito do cliente)",
        format!("{base_b2b} × {on_top_text}"),
        (base_b2b * on_top_rate).rounded(),
    );
    let received_b2b = base_b2b + tax_b2b;
    let das_b2b = t.record(
        "RN-07",
        "Híbrido, B2B: DAS sem a fatia de CBS e IBS",
        format!("{base_b2b} × {rate} × (1 − {p})"),
        (base_b2b * rate * p.complement()).rounded(),
    );
    let payable_b2b = t.record(
        "RN-07",
        "Híbrido, B2B: CBS e IBS a pagar",
        format!("{tax_b2b} − {}", input.cbs_ibs_credits),
        tax_b2b - input.cbs_ibs_credits,
    );
    let hybrid_b2b = RegimeResult {
        regime: SimplesRegime::Hybrid,
        scenario: Scenario::B2bStandardRegime,
        base: base_b2b,
        received: received_b2b,
        das: das_b2b,
        cbs_ibs_payable: payable_b2b,
        credit_passed_on: tax_b2b,
        net_result: t.record(
            "RN-08",
            "Híbrido, B2B: resultado",
            format!("{received_b2b} − {das_b2b} − {payable_b2b} − {purchases_paid}"),
            received_b2b - das_b2b - payable_b2b - purchases_paid,
        ),
    };

    // RN-09: break-even point.
    let consumer_loss = pure_total - hybrid_fc.net_result;
    let b2b_gain = hybrid_b2b.net_result - pure_total;
    let break_even = break_even(consumer_loss, b2b_gain)?;

    // Actual sales mix.
    let b2b_share = input
        .sales_to_standard_regime
        .fraction_of(sales)
        .unwrap_or(Fraction::ZERO);
    let hybrid_result = t.record(
        "RN-08",
        "Resultado do híbrido com a fatia B2B real",
        format!(
            "{b2b_share} × {} + {} × {}",
            hybrid_b2b.net_result,
            b2b_share.complement(),
            hybrid_fc.net_result
        ),
        (hybrid_b2b.net_result * b2b_share + hybrid_fc.net_result * b2b_share.complement())
            .rounded(),
    );

    // RN-15: the gain has to pay for the extra work of the hybrid regime.
    let gain = hybrid_result - pure_total;
    let annual_gain = t.record(
        "RN-15",
        "Ganho anual estimado com o híbrido",
        input.period.formula(gain),
        input.period.annualize(gain).rounded(),
    );
    let (recommendation, recommendation_reason) = if gain <= Money::ZERO {
        (
            SimplesRegime::Pure,
            RecommendationReason::PureEarnsAtLeastAsMuch,
        )
    } else if annual_gain < settings.minimum_annual_gain {
        (SimplesRegime::Pure, RecommendationReason::GainBelowMinimum)
    } else {
        (SimplesRegime::Hybrid, RecommendationReason::HybridEarnsMore)
    };

    Ok(Comparison {
        results: vec![
            pure(Scenario::FinalConsumer),
            pure(Scenario::B2bStandardRegime),
            hybrid_fc,
            hybrid_b2b,
        ],
        b2b_share,
        break_even,
        pure_result: pure_total,
        hybrid_result,
        annual_gain,
        recommendation,
        recommendation_reason,
        confidence: confidence(input.classified_fraction, b2b_share, break_even),
        trace: t.into_steps(),
    })
}

/// RN-09: `s* = consumer_loss ÷ (b2b_gain + consumer_loss)`.
fn break_even(consumer_loss: Money, b2b_gain: Money) -> Result<Option<Fraction>, CalcError> {
    if b2b_gain.value() <= Decimal::ZERO {
        // The hybrid regime gains nothing even selling only to companies: it never pays off.
        return Ok(None);
    }
    if consumer_loss.value() <= Decimal::ZERO {
        // The hybrid regime loses nothing even selling only to consumers: it always pays off.
        return Ok(Some(Fraction::ZERO));
    }
    Fraction::new(consumer_loss.value() / (b2b_gain.value() + consumer_loss.value())).map(Some)
}

/// RN-10.
fn confidence(classified: Fraction, s: Fraction, break_even: Option<Fraction>) -> Confidence {
    let near_break_even = break_even
        .map(|b| (s.value() - b.value()).abs() < Decimal::new(5, 2))
        .unwrap_or(false);
    if near_break_even || classified.value() < Decimal::new(70, 2) {
        Confidence::Low
    } else if classified.value() <= Decimal::new(90, 2) {
        Confidence::Medium
    } else {
        Confidence::High
    }
}
