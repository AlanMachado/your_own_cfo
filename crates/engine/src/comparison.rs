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
//! The exception is a credit balance the accountant chose to ignore, which depends on the CBS
//! and IBS of all the sales together; see `HybridMix`.
//!
//! Exports are not part of the comparison: they pay no CBS or IBS in either regime, so they do
//! not change the difference between them.

use std::num::NonZeroU32;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::calendar::YearMonth;
use crate::error::CalcError;
use crate::rules::{Annex, RateReduction, Rules};
use crate::settings::{CreditBalance, HybridBase, ReducedSales, Settings};
use crate::simples::{EffectiveRate, effective_rate};
use crate::trace::{CalcStep, Trace};
use crate::values::{Fraction, Money, TaxRate};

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

/// What keeps the confidence from being high (RN-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfidenceReason {
    /// 70% to 90% of the sales are classified without an assumption.
    SomeUnclassifiedSales,
    /// Less than 70% are.
    ManyUnclassifiedSales,
    /// The B2B share is less than 5 points away from the break-even point.
    NearBreakEven,
    /// Less than a year of invoices: seasonal months may weigh too much.
    ShortPeriod,
    /// The sales are too small for the RBT12 the accountant typed.
    MissingSales,
    /// Whole months of the period have no sale: invoices may be missing.
    EmptyMonths,
    /// The RBT12 came from invoices that skip whole months, so the rate may be too low.
    IncompleteRbt12,
    /// A shop or a factory without a single purchase. Without the credits of its purchases,
    /// the hybrid regime looks worse than it is.
    MissingPurchases,
}

impl ConfidenceReason {
    /// The highest confidence possible when this reason applies.
    fn ceiling(self) -> Confidence {
        match self {
            ConfidenceReason::SomeUnclassifiedSales
            | ConfidenceReason::ShortPeriod
            | ConfidenceReason::EmptyMonths => Confidence::Medium,
            ConfidenceReason::ManyUnclassifiedSales
            | ConfidenceReason::NearBreakEven
            | ConfidenceReason::MissingSales
            | ConfidenceReason::IncompleteRbt12
            | ConfidenceReason::MissingPurchases => Confidence::Low,
        }
    }
}

/// What the accountant has to look at before closing the recommendation. Changes neither the
/// numbers nor the confidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComparisonWarning {
    /// The RBT12 reached the amount chosen by the accountant. If the company passes the revenue
    /// sublimit, ICMS, ISS and IBS leave the DAS and this comparison no longer applies.
    NearSublimit,
    /// Under the hybrid regime, the period's credits are larger than the CBS and IBS owed.
    CreditBalance,
    /// The company exports. Those sales are left out of the comparison.
    ExportSales,
}

/// Where the RBT12 came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rbt12Source {
    /// Typed by the accountant on the company.
    Entered,
    /// Revenue of the RBT12 window, from the imported invoices.
    Computed,
    /// Start of activity: the average month so far, times 12, from the imported invoices.
    Proportional {
        revenue: Money,
        /// Time since the company started that the revenue covers.
        period: PeriodLength,
    },
    /// First two months of activity: there is no average yet, so the 1st bracket applies.
    FirstBracket,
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
    fn is_full_year(self) -> bool {
        match self {
            PeriodLength::Months(months) => months.get() >= 12,
            PeriodLength::Days(days) => days.get() >= 365,
        }
    }

    /// The amount at the same pace over a full year.
    pub fn annualize(self, amount: Money) -> Money {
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
    /// Whole months of the period without any sale (RN-10).
    #[serde(default)]
    pub empty_months: Vec<YearMonth>,
    pub annex: Annex,
    pub rbt12: Money,
    pub rbt12_source: Rbt12Source,
    /// The same, among the months behind an RBT12 that came from the invoices.
    #[serde(default)]
    pub rbt12_empty_months: Vec<YearMonth>,
    /// Sales to individuals (CPF, or NFC-e without a recipient).
    pub sales_to_individuals: Money,
    /// Sales to standard-regime companies, which take the credit.
    pub sales_to_standard_regime: Money,
    /// Sales to companies paying IBS and CBS in the DAS: they take no credit,
    /// so they count as final consumers.
    pub sales_to_simples: Money,
    /// Sales abroad, net of returns. Not in any of the amounts above.
    #[serde(default)]
    pub export_sales: Money,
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
    /// Negative when credits exceed debits (credit balance), whatever the accountant chose to
    /// do with it.
    pub cbs_ibs_payable: Money,
    /// Credit the customer can take with the invoice.
    pub credit_passed_on: Money,
    /// Received − DAS − CBS/IBS payable − purchases paid. An ignored credit balance counts as
    /// zero payable.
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

/// Part of the sales under the same CBS and IBS rate of the standard regime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SalesAtRate {
    /// `None` for the full rate.
    pub reduction: Option<RateReduction>,
    pub share: Fraction,
    /// CBS and IBS together.
    pub rate: TaxRate,
}

/// What the comparison would say with another share of sales to companies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensitivityPoint {
    pub b2b_share: Fraction,
    pub annual_gain: Money,
    pub recommendation: SimplesRegime,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comparison {
    /// 2 regimes × 2 scenarios, calculated with the period's total sales.
    pub results: Vec<RegimeResult>,
    /// Bracket, effective rate and shares used (RN-02).
    pub effective_rate: EffectiveRate,
    /// CBS and IBS rates of the sales under the hybrid regime, the full one first.
    pub sales_rates: Vec<SalesAtRate>,
    /// `s`: sales to standard-regime companies ÷ total sales.
    pub b2b_share: Fraction,
    /// `s*`: above it the hybrid regime is better. `None` when the hybrid never pays off.
    pub break_even: Option<Fraction>,
    /// Result of each regime with the actual sales mix.
    pub pure_result: Money,
    pub hybrid_result: Money,
    /// `hybrid − pure` over a full year (RN-15). Negative when the pure regime earns more.
    pub annual_gain: Money,
    /// Hybrid credits above the CBS and IBS owed with the actual sales mix; zero without any.
    pub credit_balance: Money,
    pub recommendation: SimplesRegime,
    pub recommendation_reason: RecommendationReason,
    /// The same comparison with 10 points less and 10 points more of sales to companies, never
    /// below 0% or above 100% (RF-05).
    pub sensitivity: Vec<SensitivityPoint>,
    pub confidence: Confidence,
    /// Everything that lowers the confidence; empty when it is high.
    pub confidence_reasons: Vec<ConfidenceReason>,
    pub warnings: Vec<ComparisonWarning>,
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

/// The rates that apply to the sales, from the shares the accountant informed.
fn sales_rates(reduced: &ReducedSales, rules: &Rules) -> Result<Vec<SalesAtRate>, CalcError> {
    let mut parts = vec![SalesAtRate {
        reduction: None,
        share: reduced.full_rate_share()?,
        rate: rules.total_rate()?,
    }];
    for (reduction, share) in reduced.iter() {
        parts.push(SalesAtRate {
            reduction: Some(reduction),
            share,
            rate: rules.reduced_rate(reduction)?,
        });
    }
    parts.retain(|part| part.share > Fraction::ZERO);
    Ok(parts)
}

/// CBS and IBS charged on top of a part of the sales, and how to show the rate.
struct OnTop {
    share: Fraction,
    /// Over the whole operation, so it is smaller than the legal rate when ICMS and ISS leave
    /// the base (RN-14).
    rate: TaxRate,
    text: String,
}

/// Total price without the CBS and IBS in it: `price ÷ (1 + rate)`, part by part.
fn without_tax(price: Money, parts: &[OnTop]) -> (Money, String) {
    let text = match parts {
        [only] => format!("{price} ÷ (1 + {})", only.text),
        _ => join(parts, |p| {
            format!("{price} × {} ÷ (1 + {})", p.share, p.text)
        }),
    };
    let base: Money = parts
        .iter()
        .map(|p| (price * p.share).excluding_tax_on_top(p.rate))
        .sum();
    (base.rounded(), text)
}

/// CBS and IBS over a base, part by part.
fn tax_on(base: Money, parts: &[OnTop]) -> (Money, String) {
    let text = match parts {
        [only] => format!("{base} × {}", only.text),
        _ => format!(
            "{base} × ({})",
            join(parts, |p| format!("{} × {}", p.share, p.text))
        ),
    };
    let tax: Money = parts.iter().map(|p| base * p.share * p.rate).sum();
    (tax.rounded(), text)
}

fn join(parts: &[OnTop], show: impl Fn(&OnTop) -> String) -> String {
    parts.iter().map(show).collect::<Vec<_>>().join(" + ")
}

/// The hybrid result for any share of sales to companies.
struct HybridMix {
    consumer: RegimeResult,
    company: RegimeResult,
    purchases_paid: Money,
    policy: CreditBalance,
}

impl HybridMix {
    fn mixed(&self, s: Fraction, value: impl Fn(&RegimeResult) -> Money) -> Money {
        value(&self.company) * s + value(&self.consumer) * s.complement()
    }

    /// CBS and IBS of all the sales together; negative when there is a credit balance.
    fn payable(&self, s: Fraction) -> Money {
        self.mixed(s, |r| r.cbs_ibs_payable)
    }

    fn before_cbs_ibs(&self, r: &RegimeResult) -> Money {
        r.received - r.das - self.purchases_paid
    }

    /// Ignoring the credit balance of each scenario and then mixing them would be wrong: the
    /// credits left from the sales to consumers pay the tax on the sales to companies.
    fn result(&self, s: Fraction) -> Money {
        match self.policy {
            CreditBalance::CountAsGain => self.mixed(s, |r| r.net_result),
            CreditBalance::Ignore => {
                self.mixed(s, |r| self.before_cbs_ibs(r)) - due(self.payable(s), self.policy)
            }
        }
    }

    fn result_formula(&self, s: Fraction) -> String {
        let mix = |company: Money, consumer: Money| {
            format!("{s} × {company} + {} × {consumer}", s.complement())
        };
        match self.policy {
            CreditBalance::CountAsGain => mix(self.company.net_result, self.consumer.net_result),
            CreditBalance::Ignore => format!(
                "{} − {}",
                mix(
                    self.before_cbs_ibs(&self.company),
                    self.before_cbs_ibs(&self.consumer)
                ),
                due(self.payable(s), self.policy)
            ),
        }
    }
}

/// What leaves the company for a CBS and IBS balance; negative when it comes in.
fn due(payable: Money, policy: CreditBalance) -> Money {
    match policy {
        CreditBalance::CountAsGain => payable,
        CreditBalance::Ignore => payable.max(Money::ZERO),
    }
}

/// RN-15: the gain has to pay for the extra work of the hybrid regime.
fn recommend(
    gain: Money,
    annual_gain: Money,
    minimum: Money,
) -> (SimplesRegime, RecommendationReason) {
    if gain <= Money::ZERO {
        (
            SimplesRegime::Pure,
            RecommendationReason::PureEarnsAtLeastAsMuch,
        )
    } else if annual_gain < minimum {
        (SimplesRegime::Pure, RecommendationReason::GainBelowMinimum)
    } else {
        (SimplesRegime::Hybrid, RecommendationReason::HybridEarnsMore)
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
        (input.export_sales, "export_sales"),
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
    record_effective_rate(input, rules, &eff, &mut t)?;
    let p = eff.apportionment.cbs_ibs()?;
    let sales_rates = sales_rates(&settings.reduced_sales, rules)?;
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
    let on_top: Vec<OnTop> = sales_rates
        .iter()
        .map(|part| {
            let (rate, text) = match &taxed_share {
                None => (part.rate, part.rate.to_string()),
                Some((share, text)) => (part.rate * *share, format!("{} × {text}", part.rate)),
            };
            OnTop {
                share: part.share,
                rate,
                text,
            }
        })
        .collect();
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
    let (base_fc, formula) = without_tax(sales, &on_top);
    t.record(
        "RN-08",
        "Híbrido, consumidor final: base mantendo o preço total",
        formula,
        base_fc,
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
    let due_fc = due(payable_fc, settings.credit_balance);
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
            format!("{sales} − {das_fc} − {due_fc} − {purchases_paid}"),
            sales - das_fc - due_fc - purchases_paid,
        ),
    };

    // RN-07 + RN-08: hybrid selling to standard-regime companies, same customer net cost.
    let base_b2b = t.record(
        "RN-08",
        "Híbrido, B2B: base mantendo o custo líquido do cliente",
        format!("{sales} − {credit_pure}"),
        sales - credit_pure,
    );
    let (tax_b2b, formula) = tax_on(base_b2b, &on_top);
    t.record(
        "RN-07",
        "Híbrido, B2B: CBS e IBS destacados (crédito do cliente)",
        formula,
        tax_b2b,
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
    let due_b2b = due(payable_b2b, settings.credit_balance);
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
            format!("{received_b2b} − {das_b2b} − {due_b2b} − {purchases_paid}"),
            received_b2b - das_b2b - due_b2b - purchases_paid,
        ),
    };

    let mix = HybridMix {
        consumer: hybrid_fc,
        company: hybrid_b2b,
        purchases_paid,
        policy: settings.credit_balance,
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
    let payable = mix.payable(b2b_share).rounded();
    let credit_balance = if payable.is_negative() {
        t.record(
            "RN-07",
            "CBS e IBS a pagar com a fatia B2B real (negativo: saldo credor)",
            format!(
                "{b2b_share} × {payable_b2b} + {} × {payable_fc}",
                b2b_share.complement()
            ),
            payable,
        );
        -payable
    } else {
        Money::ZERO
    };
    let hybrid_result = t.record(
        "RN-08",
        "Resultado do híbrido com a fatia B2B real",
        mix.result_formula(b2b_share),
        mix.result(b2b_share).rounded(),
    );

    let gain = hybrid_result - pure_total;
    let annual_gain = t.record(
        "RN-15",
        "Ganho anual estimado com o híbrido",
        input.period.formula(gain),
        input.period.annualize(gain).rounded(),
    );
    let (recommendation, recommendation_reason) =
        recommend(gain, annual_gain, settings.minimum_annual_gain);

    let sensitivity = neighbours(b2b_share)?
        .into_iter()
        .map(|s| {
            let gain = mix.result(s).rounded() - pure_total;
            let annual_gain = input.period.annualize(gain).rounded();
            SensitivityPoint {
                b2b_share: s,
                annual_gain,
                recommendation: recommend(gain, annual_gain, settings.minimum_annual_gain).0,
            }
        })
        .collect();

    let mut confidence_reasons = confidence_reasons(input, b2b_share, break_even);
    if sales_are_missing(input, sales, settings.minimum_sales_coverage, &mut t) {
        confidence_reasons.push(ConfidenceReason::MissingSales);
    }

    Ok(Comparison {
        results: vec![
            pure(Scenario::FinalConsumer),
            pure(Scenario::B2bStandardRegime),
            hybrid_fc,
            hybrid_b2b,
        ],
        effective_rate: eff,
        sales_rates,
        b2b_share,
        break_even,
        pure_result: pure_total,
        hybrid_result,
        annual_gain,
        credit_balance,
        recommendation,
        recommendation_reason,
        sensitivity,
        confidence: confidence(&confidence_reasons),
        confidence_reasons,
        warnings: warnings(input, rules, settings, credit_balance),
        trace: t.into_steps(),
    })
}

/// RN-02: shows where the effective rate came from and, when the ISS reached its cap, the split
/// of what is left.
fn record_effective_rate(
    input: &ComparisonInput,
    rules: &Rules,
    eff: &EffectiveRate,
    t: &mut Trace,
) -> Result<(), CalcError> {
    let bracket = rules.bracket(input.annex, input.rbt12)?;
    if let Rbt12Source::Proportional { revenue, period } = input.rbt12_source {
        t.record(
            "RN-02",
            "RBT12 de empresa em início de atividade: média do período levada a 12 meses",
            period.formula(revenue),
            input.rbt12.rounded(),
        );
    }
    t.record(
        "RN-02",
        &format!(
            "DAS de 12 meses na {}ª faixa do Anexo {} (alíquota efetiva de {})",
            eff.bracket,
            input.annex.as_str(),
            eff.rate
        ),
        format!(
            "{} × {} − {}",
            input.rbt12, bracket.nominal_rate, bracket.deduction
        ),
        (input.rbt12 * eff.rate).rounded(),
    );
    if let Some(cap) = bracket.iss_cap.filter(|_| eff.iss_capped) {
        let above_iss = TaxRate::new(eff.rate.value() - cap.iss_rate.value())?;
        t.record(
            "RN-02",
            &format!(
                "CBS e IBS dentro do DAS de 12 meses, com o ISS limitado a {}",
                cap.iss_rate
            ),
            format!(
                "{} × ({} − {}) × ({} + {})",
                input.rbt12, eff.rate, cap.iss_rate, cap.cbs, cap.ibs
            ),
            (input.rbt12 * above_iss * cap.cbs.checked_add(cap.ibs)?).rounded(),
        );
    }
    Ok(())
}

/// RN-09: `s* = consumer_loss ÷ (b2b_gain + consumer_loss)`.
///
/// It also holds when the credit balance is ignored, although that bends the result. A balance
/// left after selling only to consumers means the hybrid regime owes no CBS or IBS and pays a
/// smaller DAS, so it already earns more there; without that balance the line is straight.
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

/// `s` 10 points below and above, within 0% and 100%. A point that does not move is left out.
fn neighbours(s: Fraction) -> Result<Vec<Fraction>, CalcError> {
    let step = Decimal::new(10, 2);
    let lower = Fraction::new((s.value() - step).max(Decimal::ZERO))?;
    let upper = Fraction::new((s.value() + step).min(Decimal::ONE))?;
    Ok([lower, upper].into_iter().filter(|p| *p != s).collect())
}

/// RN-10, from the quality of the data and the distance to the break-even point.
fn confidence_reasons(
    input: &ComparisonInput,
    s: Fraction,
    break_even: Option<Fraction>,
) -> Vec<ConfidenceReason> {
    let mut reasons = Vec::new();
    if input.classified_fraction < Fraction::percent(70) {
        reasons.push(ConfidenceReason::ManyUnclassifiedSales);
    } else if input.classified_fraction <= Fraction::percent(90) {
        reasons.push(ConfidenceReason::SomeUnclassifiedSales);
    }
    if break_even.is_some_and(|b| (s.value() - b.value()).abs() < Decimal::new(5, 2)) {
        reasons.push(ConfidenceReason::NearBreakEven);
    }
    if !input.period.is_full_year() {
        reasons.push(ConfidenceReason::ShortPeriod);
    }
    if !input.empty_months.is_empty() {
        reasons.push(ConfidenceReason::EmptyMonths);
    }
    if !input.rbt12_empty_months.is_empty() {
        reasons.push(ConfidenceReason::IncompleteRbt12);
    }
    let purchases =
        input.purchases_with_credit + input.cbs_ibs_credits + input.purchases_without_credit;
    // A service company may well buy nothing; a shop or a factory always buys.
    if purchases.is_zero() && matches!(input.annex, Annex::I | Annex::II) {
        reasons.push(ConfidenceReason::MissingPurchases);
    }
    reasons
}

/// RN-10: compares the period's sales, brought to a year, with the RBT12 the accountant
/// typed. A computed RBT12 comes from the same invoices, so it cannot reveal missing ones.
fn sales_are_missing(
    input: &ComparisonInput,
    sales: Money,
    minimum_coverage: Fraction,
    t: &mut Trace,
) -> bool {
    if input.rbt12_source != Rbt12Source::Entered || input.rbt12.is_zero() {
        return false;
    }
    let yearly_sales = t.record(
        "RN-10",
        "Vendas do período levadas a um ano",
        input.period.formula(sales),
        input.period.annualize(sales).rounded(),
    );
    let expected = t.record(
        "RN-10",
        "Mínimo de vendas esperado para o RBT12 informado",
        format!("{} × {minimum_coverage}", input.rbt12),
        (input.rbt12 * minimum_coverage).rounded(),
    );
    yearly_sales < expected
}

fn warnings(
    input: &ComparisonInput,
    rules: &Rules,
    settings: &Settings,
    credit_balance: Money,
) -> Vec<ComparisonWarning> {
    // RN-02: an RBT12 above the sublimit never gets here; close to it, the accountant is warned.
    let near_sublimit =
        rules.revenue_sublimit.is_some() && input.rbt12 >= settings.sublimit_alert_from;
    [
        (near_sublimit, ComparisonWarning::NearSublimit),
        (!credit_balance.is_zero(), ComparisonWarning::CreditBalance),
        (
            !input.export_sales.is_zero(),
            ComparisonWarning::ExportSales,
        ),
    ]
    .into_iter()
    .filter_map(|(applies, warning)| applies.then_some(warning))
    .collect()
}

fn confidence(reasons: &[ConfidenceReason]) -> Confidence {
    let limited_to = |level| reasons.iter().any(|r| r.ceiling() == level);
    if limited_to(Confidence::Low) {
        Confidence::Low
    } else if limited_to(Confidence::Medium) {
        Confidence::Medium
    } else {
        Confidence::High
    }
}
