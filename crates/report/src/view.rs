//! The report's texts. Everything here is read by accountants and their clients, so it is in
//! Portuguese and uses the Brazilian formats; the template receives finished strings.

use chrono::{Datelike, NaiveDate};
use engine::{
    ComparisonWarning, Confidence, ConfidenceReason, CreditBalance, Fraction, HybridBase, Money,
    PeriodLength, Rbt12Source, RecommendationReason, RegimeResult, SaleCfops, Scenario,
    SettingSource, SimplesRegime, TestPeriodCredit, YearMonth,
};
use serde::Serialize;

use crate::ComparisonReport;

#[derive(Debug, Serialize)]
pub struct View {
    title: String,
    /// `[year, month, day]`, for the PDF metadata.
    date: [i32; 3],
    office: String,
    company: String,
    cnpj: String,
    semester: String,
    /// Shown before anything else: what can make the whole comparison wrong for this company.
    alerts: Vec<String>,
    recommendation: String,
    recommendation_detail: String,
    decision: Option<DecisionView>,
    confidence: &'static str,
    /// What keeps the confidence from being high.
    cautions: Vec<String>,
    pure_result: String,
    hybrid_result: String,
    difference: String,
    annual_difference: String,
    scale: ScaleView,
    /// Share of sales to companies, yearly difference and recommendation; today's row included.
    sensitivity: Vec<SensitivityRow>,
    scenario_rows: Vec<[String; 4]>,
    scenario_note: String,
    assumptions: Vec<[String; 2]>,
    criteria: Vec<[String; 3]>,
    rules: String,
    footer: String,
}

#[derive(Debug, Serialize)]
struct DecisionView {
    regime: &'static str,
    /// The accountant chose the other regime.
    against_recommendation: bool,
    who: String,
    reason: String,
}

/// The line from 0% to 100% of sales to companies, with today's share and the break-even point.
#[derive(Debug, Serialize)]
struct ScaleView {
    text: String,
    share_label: String,
    /// Position in percent, as text so that no binary floating point is involved here.
    share: String,
    break_even_label: Option<String>,
    break_even: Option<String>,
}

#[derive(Debug, Serialize)]
struct SensitivityRow {
    share: String,
    annual_difference: String,
    regime: &'static str,
    today: bool,
}

fn regime_name(regime: SimplesRegime) -> &'static str {
    match regime {
        SimplesRegime::Pure => "Simples puro",
        SimplesRegime::Hybrid => "Simples híbrido",
    }
}

fn day(date: NaiveDate) -> String {
    date.format("%d/%m/%Y").to_string()
}

/// `12345678000199` → `12.345.678/0001-99`. Anything with another length is shown as it is.
fn cnpj(raw: &str) -> String {
    let c: Vec<char> = raw.trim().chars().collect();
    if c.len() != 14 {
        return raw.trim().to_owned();
    }
    let part = |from: usize, to: usize| c[from..to].iter().collect::<String>();
    format!(
        "{}.{}.{}/{}-{}",
        part(0, 2),
        part(2, 5),
        part(5, 8),
        part(8, 12),
        part(12, 14)
    )
}

/// `1240` → `1.240`.
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push('.');
        }
        grouped.push(c);
    }
    grouped
}

fn count(n: u32, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

fn magnitude(value: Money) -> Money {
    if value.is_negative() { -value } else { value }
}

/// Position on the scale, `26.35` for 26.35%.
fn position(share: Fraction) -> String {
    let percent = share.rounded(4).to_string();
    percent.trim_end_matches('%').replace(',', ".")
}

impl View {
    pub fn new(r: &ComparisonReport<'_>) -> View {
        let c = r.comparison;
        let half = if r.semester.0.month() == 1 { 1 } else { 2 };
        let semester = format!("{half}º semestre de {}", r.semester.0.year());
        View {
            title: format!("Simples puro ou híbrido: {}, {semester}", r.company),
            date: [
                r.calculated_on.year(),
                r.calculated_on.month().cast_signed(),
                r.calculated_on.day().cast_signed(),
            ],
            office: r.office.to_owned(),
            company: r.company.to_owned(),
            cnpj: cnpj(r.cnpj),
            semester,
            alerts: alerts(r),
            recommendation: regime_name(c.recommendation).to_owned(),
            recommendation_detail: recommendation_detail(r),
            decision: r.decision.as_ref().map(|d| DecisionView {
                regime: regime_name(d.regime),
                against_recommendation: d.regime != c.recommendation,
                who: format!("{}, em {}", d.decided_by, day(d.decided_on)),
                reason: d.reason.to_owned(),
            }),
            confidence: match c.confidence {
                Confidence::High => "alta",
                Confidence::Medium => "média",
                Confidence::Low => "baixa",
            },
            cautions: c
                .confidence_reasons
                .iter()
                .map(|reason| caution(reason, r))
                .collect(),
            pure_result: c.pure_result.to_string(),
            hybrid_result: c.hybrid_result.to_string(),
            difference: c.hybrid_gain().to_string(),
            annual_difference: c.annual_gain.to_string(),
            scale: scale(c.b2b_share, c.break_even),
            sensitivity: sensitivity(r),
            scenario_rows: scenario_rows(r),
            scenario_note: scenario_note(r),
            assumptions: assumptions(r),
            criteria: criteria(r),
            rules: rules(r),
            footer: format!(
                "Cálculo {}, de {}. Motor {}.",
                r.calculation_id,
                day(r.calculated_on),
                r.engine_version
            ),
        }
    }
}

fn recommendation_detail(r: &ComparisonReport<'_>) -> String {
    let gain = r.comparison.annual_gain;
    match r.comparison.recommendation_reason {
        RecommendationReason::HybridEarnsMore => format!(
            "Com as vendas analisadas, o híbrido deixaria {gain} a mais por ano na empresa."
        ),
        RecommendationReason::GainBelowMinimum => format!(
            "O híbrido deixaria {gain} a mais por ano na empresa, menos que o ganho mínimo de {} \
             definido pelo contador.",
            r.settings.values.minimum_annual_gain
        ),
        RecommendationReason::PureEarnsAtLeastAsMuch if gain.is_zero() => {
            "Com as vendas analisadas, os dois regimes deixam o mesmo valor na empresa.".to_owned()
        }
        RecommendationReason::PureEarnsAtLeastAsMuch => format!(
            "Com as vendas analisadas, o híbrido deixaria {} a menos por ano na empresa.",
            magnitude(gain)
        ),
    }
}

fn alerts(r: &ComparisonReport<'_>) -> Vec<String> {
    let mut alerts = Vec::new();
    if r.rules.validation.is_none() {
        alerts.push(
            "As regras legais usadas neste cálculo ainda não foram validadas por um contador. Não \
             use este relatório para decidir."
                .to_owned(),
        );
    }
    for warning in &r.comparison.warnings {
        alerts.push(match warning {
            ComparisonWarning::NearSublimit => {
                let sublimit = r
                    .rules
                    .revenue_sublimit
                    .map(|limit| format!(" de {limit}"))
                    .unwrap_or_default();
                format!(
                    "O faturamento de 12 meses, de {}, está perto do sublimite{sublimit}. Se a \
                     empresa passar dele, ICMS, ISS e IBS saem do DAS, e esta comparação deixa \
                     de valer. O contador precisa conferir o caso antes de fechar a opção.",
                    r.input.rbt12
                )
            }
            ComparisonWarning::CreditBalance => credit_balance_alert(r),
            ComparisonWarning::ExportSales => format!(
                "As exportações, de {}, ficaram fora da comparação, porque não pagam CBS e IBS em \
                 nenhum dos dois regimes. As compras ligadas a elas continuam na conta.",
                r.input.export_sales
            ),
        });
    }
    alerts
}

fn credit_balance_alert(r: &ComparisonReport<'_>) -> String {
    let outcome = match r.settings.values.credit_balance {
        CreditBalance::CountAsGain => {
            "Esse saldo conta como ganho, mas não é dinheiro na hora: a empresa o compensa em \
             outros meses ou pede o ressarcimento, que pode levar até 180 dias."
        }
        CreditBalance::Ignore => "Por escolha do contador, esse saldo ficou fora do resultado.",
    };
    format!(
        "No híbrido, os créditos das compras passam da CBS e do IBS devidos em {} no período. \
         {outcome}",
        r.comparison.credit_balance
    )
}

fn sensitivity(r: &ComparisonReport<'_>) -> Vec<SensitivityRow> {
    let c = r.comparison;
    let row = |share: Fraction, annual_gain: Money, regime, today| SensitivityRow {
        share: share.to_string(),
        annual_difference: annual_gain.to_string(),
        regime: regime_name(regime),
        today,
    };
    let (below, above): (Vec<_>, Vec<_>) = c
        .sensitivity
        .iter()
        .partition(|p| p.b2b_share < c.b2b_share);
    let other =
        |p: &engine::SensitivityPoint| row(p.b2b_share, p.annual_gain, p.recommendation, false);
    let mut rows: Vec<_> = below.into_iter().map(other).collect();
    rows.push(row(c.b2b_share, c.annual_gain, c.recommendation, true));
    rows.extend(above.into_iter().map(other));
    rows
}

fn scenario_note(r: &ComparisonReport<'_>) -> String {
    let hybrid_payable = |x: &RegimeResult| x.cbs_ibs_payable;
    let any_balance = r
        .comparison
        .results
        .iter()
        .any(|x| hybrid_payable(x).is_negative());
    let balance = match (any_balance, r.settings.values.credit_balance) {
        (false, _) => "",
        (true, CreditBalance::CountAsGain) => " Um valor negativo é saldo credor.",
        (true, CreditBalance::Ignore) => {
            " Um valor negativo é saldo credor e não entrou no que fica na empresa."
        }
    };
    format!(
        "CBS e IBS por fora já descontam os créditos das compras.{balance} Cada coluna do híbrido \
         supõe que todas as vendas foram para aquele tipo de cliente; o resultado do período usa a \
         divisão real, com {} para empresas do regime regular.",
        r.comparison.b2b_share
    )
}

/// The rates the hybrid regime applies to the sales.
fn sales_rates(r: &ComparisonReport<'_>) -> String {
    let parts = &r.comparison.sales_rates;
    if let [only] = parts.as_slice() {
        // Forgetting to mark reduced sales is the likely mistake, so the report says it.
        let unmarked = if only.reduction.is_none() {
            ". Nenhuma foi marcada com alíquota reduzida"
        } else {
            ""
        };
        return format!("No híbrido, {} em todas{unmarked}.", only.rate);
    }
    let parts = parts.iter().enumerate().map(|(i, p)| {
        let of_sales = if i == 0 { " das vendas" } else { "" };
        format!("{} em {}{of_sales}", p.rate, p.share)
    });
    format!("No híbrido, {}.", and_list(parts.collect()))
}

/// `a, b e c`.
fn and_list(mut parts: Vec<String>) -> String {
    match parts.pop() {
        Some(last) if !parts.is_empty() => format!("{} e {last}", parts.join(", ")),
        Some(only) => only,
        None => String::new(),
    }
}

/// `["2026-03", "2026-04", "2026-07"]` → `03/2026 a 04/2026 e 07/2026`.
fn month_list(months: &[YearMonth]) -> String {
    let show = |m: YearMonth| format!("{:02}/{}", m.month(), m.year());
    let mut runs: Vec<(YearMonth, YearMonth)> = Vec::new();
    for month in months {
        match runs.last_mut() {
            Some((_, last)) if last.next() == *month => *last = *month,
            _ => runs.push((*month, *month)),
        }
    }
    let parts = runs
        .into_iter()
        .map(|(first, last)| {
            if first == last {
                show(first)
            } else {
                format!("{} a {}", show(first), show(last))
            }
        })
        .collect();
    and_list(parts)
}

fn caution(reason: &ConfidenceReason, r: &ComparisonReport<'_>) -> String {
    match reason {
        ConfidenceReason::EmptyMonths => {
            return format!(
                "Não há nota de venda em {}. Podem faltar notas.",
                month_list(&r.input.empty_months)
            );
        }
        ConfidenceReason::IncompleteRbt12 => {
            let new_company = if r.activity_started_on.is_none() {
                " Se a empresa é nova, falta informar a data de abertura."
            } else {
                ""
            };
            return format!(
                "O faturamento de 12 meses foi calculado sem nenhuma venda em {}. Se faltam \
                 notas, a alíquota pode ser maior.{new_company}",
                month_list(&r.input.rbt12_empty_months)
            );
        }
        ConfidenceReason::MissingPurchases => {
            "Nenhuma compra foi importada. Sem os créditos das compras, o híbrido parece pior do \
             que é."
        }
        ConfidenceReason::ShortPeriod => {
            "As notas cobrem menos de 12 meses, então meses de venda fora do comum pesam mais."
        }
        ConfidenceReason::SomeUnclassifiedSales => {
            "De 10% a 30% das notas de venda são de clientes que o contador ainda não classificou."
        }
        ConfidenceReason::ManyUnclassifiedSales => {
            "Mais de 30% das notas de venda são de clientes que o contador ainda não classificou."
        }
        ConfidenceReason::NearBreakEven => {
            "A divisão das vendas está a menos de 5 pontos do empate entre os dois regimes. Uma \
             mudança pequena inverte a recomendação."
        }
        ConfidenceReason::MissingSales => {
            "As vendas do período, levadas a um ano, são menores que o esperado para o faturamento \
             informado. Podem faltar notas."
        }
    }
    .to_owned()
}

fn scale(share: Fraction, break_even: Option<Fraction>) -> ScaleView {
    let today = format!("{share} das vendas vão para empresas do regime regular");
    let text = match break_even {
        None => format!("{today}. Mesmo vendendo tudo para elas, o híbrido não compensaria."),
        Some(b) if b == Fraction::ZERO => {
            format!("{today}. O híbrido compensa com qualquer divisão das vendas.")
        }
        Some(b) => format!("{today}. O híbrido passa a compensar acima de {b}."),
    };
    let marked = break_even.filter(|b| *b != Fraction::ZERO);
    ScaleView {
        text,
        share_label: format!("Hoje: {share}"),
        share: position(share),
        break_even_label: marked.map(|b| format!("Empate: {b}")),
        break_even: marked.map(position),
    }
}

fn scenario_rows(r: &ComparisonReport<'_>) -> Vec<[String; 4]> {
    let find = |regime, scenario| {
        r.comparison
            .results
            .iter()
            .find(|x| x.regime == regime && x.scenario == scenario)
    };
    let columns = [
        find(SimplesRegime::Pure, Scenario::FinalConsumer),
        find(SimplesRegime::Hybrid, Scenario::FinalConsumer),
        find(SimplesRegime::Hybrid, Scenario::B2bStandardRegime),
    ];
    let row = |label: &str, value: fn(&RegimeResult) -> Money| {
        let cell = |i: usize| columns[i].map(|c| value(c).to_string()).unwrap_or_default();
        [label.to_owned(), cell(0), cell(1), cell(2)]
    };
    let purchases = (r.input.purchases_with_credit
        + r.input.cbs_ibs_credits
        + r.input.purchases_without_credit)
        .to_string();
    vec![
        row("Recebido dos clientes", |c| c.received),
        [
            "Compras".to_owned(),
            purchases.clone(),
            purchases.clone(),
            purchases,
        ],
        row("DAS", |c| c.das),
        row("CBS e IBS por fora", |c| c.cbs_ibs_payable),
        row("Fica na empresa", |c| c.net_result),
        row("Crédito para o cliente", |c| c.credit_passed_on),
    ]
}

fn assumptions(r: &ComparisonReport<'_>) -> Vec<[String; 2]> {
    let s = r.summary;
    let eff = &r.comparison.effective_rate;
    let purchases = s.purchases_with_credit_count
        + s.purchases_with_simples_credit_count
        + s.purchases_without_credit_count;
    let mut rows = vec![
        [
            "Notas".to_owned(),
            format!(
                "De {} a {}: {} ({} a consumidor final, {} a empresas do regime regular, {} a \
                 empresas do Simples) e {}.",
                day(r.period.0),
                day(r.period.1),
                count(s.sales_count, "venda", "vendas"),
                thousands(s.sales_to_individuals_count),
                thousands(s.sales_to_standard_regime_count),
                thousands(s.sales_to_simples_count),
                count(purchases, "compra", "compras"),
            ),
        ],
        [
            "Faturamento de 12 meses".to_owned(),
            match (r.input.rbt12_source, r.rbt12_invoices) {
                (Rbt12Source::Computed, Some(n)) => format!(
                    "{} (RBT12), calculado de {}.",
                    r.input.rbt12,
                    count(n, "nota", "notas")
                ),
                (Rbt12Source::Computed, None) => {
                    format!("{} (RBT12), calculado das notas.", r.input.rbt12)
                }
                (Rbt12Source::Entered, _) => {
                    format!("{} (RBT12), informado pelo contador.", r.input.rbt12)
                }
                (Rbt12Source::Proportional { period, .. }, n) => format!(
                    "{} (RBT12), proporcional: média de {} de atividade, levada a 12 meses{}.",
                    r.input.rbt12,
                    match period {
                        PeriodLength::Months(m) => count(m.get(), "mês", "meses"),
                        PeriodLength::Days(d) => count(d.get(), "dia", "dias"),
                    },
                    n.map(|n| format!(", de {}", count(n, "nota", "notas")))
                        .unwrap_or_default()
                ),
                (Rbt12Source::FirstBracket, _) => {
                    "Nos dois primeiros meses de atividade, vale a 1ª faixa.".to_owned()
                }
            },
        ],
        [
            "Tabela do Simples".to_owned(),
            format!(
                "Anexo {}, {}ª faixa, alíquota efetiva de {}{}.",
                r.input.annex.as_str(),
                eff.bracket,
                eff.rate,
                if eff.iss_capped {
                    ", com o ISS no teto"
                } else {
                    ""
                }
            ),
        ],
        ["CBS e IBS das vendas".to_owned(), sales_rates(r)],
        [
            "Preços".to_owned(),
            "Nos dois regimes, o consumidor final paga o mesmo total, e a empresa cliente tem o \
             mesmo custo depois do crédito. O preço dos fornecedores não muda."
                .to_owned(),
        ],
        [
            "Semestre".to_owned(),
            "Vendas e compras seguem o padrão do período analisado.".to_owned(),
        ],
    ];
    if let Some(opened) = r.activity_started_on {
        rows.push([
            "Abertura da empresa".to_owned(),
            format!("{}.", day(opened)),
        ]);
    }
    if s.assumed_standard_count > 0 {
        rows.push([
            "Clientes sem classificação".to_owned(),
            format!(
                "{} para CNPJ não classificado {} como regime regular.",
                count(s.assumed_standard_count, "venda", "vendas"),
                if s.assumed_standard_count == 1 {
                    "contou"
                } else {
                    "contaram"
                }
            ),
        ]);
    }
    if !s.converted_credits.is_zero() || !s.estimated_credits.is_zero() {
        rows.push([
            "Créditos das compras".to_owned(),
            format!(
                "Do total de {}, {} vêm de notas do período de teste, convertidas às alíquotas em \
                 vigor, e {} são estimativa.",
                r.input.cbs_ibs_credits, s.converted_credits, s.estimated_credits
            ),
        ]);
    }
    let without_tax: Vec<_> = [
        (s.standard_suppliers_without_tax_count, "do regime regular"),
        (s.simples_suppliers_without_tax_count, "do Simples"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, supplier)| format!("{} de fornecedor {supplier}", count(n, "compra", "compras")))
    .collect();
    if !without_tax.is_empty() {
        rows.push([
            "Compras sem destaque".to_owned(),
            format!(
                "{} sem CBS e IBS na nota, contadas sem crédito.",
                and_list(without_tax)
            ),
        ]);
    }
    rows
}

fn criteria(r: &ComparisonReport<'_>) -> Vec<[String; 3]> {
    let v = &r.settings.values;
    let s = &r.settings.sources;
    let row = |label: &str, value: String, source: SettingSource| {
        let source = match source {
            SettingSource::System => "Padrão do sistema",
            SettingSource::Office => "Escritório",
            SettingSource::Company => "Empresa",
        };
        [label.to_owned(), value, source.to_owned()]
    };
    let mut rows = vec![
        row(
            "Base da CBS e do IBS no híbrido",
            match v.hybrid_base {
                HybridBase::FullAmount => "Valor total da venda",
                HybridBase::ExcludingIcmsIss => "Valor da venda sem ICMS e ISS",
            }
            .to_owned(),
            s.hybrid_base,
        ),
        row(
            "CFOPs contados como venda",
            match &v.sale_cfops {
                SaleCfops::All => "Todos".to_owned(),
                SaleCfops::Only(list) => {
                    let list: Vec<_> = list.iter().map(|c| c.as_str()).collect();
                    list.join(", ")
                }
            },
            s.sale_cfops,
        ),
        row(
            "Crédito de notas do período de teste",
            match v.test_period_credit {
                TestPeriodCredit::AsShown => "Como está na nota",
                TestPeriodCredit::Convert => "Convertido às alíquotas em vigor",
                TestPeriodCredit::ConvertAndEstimate => "Convertido ou estimado",
            }
            .to_owned(),
            s.test_period_credit,
        ),
    ];
    if v.test_period_credit == TestPeriodCredit::ConvertAndEstimate {
        rows.push(row(
            "Crédito estimado de fornecedor do Simples",
            v.simples_supplier_credit_rate.to_string(),
            s.simples_supplier_credit_rate,
        ));
    }
    rows.extend([
        row(
            "Ganho anual mínimo para indicar o híbrido",
            v.minimum_annual_gain.to_string(),
            s.minimum_annual_gain,
        ),
        row(
            "Vendas mínimas sobre o RBT12 informado",
            v.minimum_sales_coverage.to_string(),
            s.minimum_sales_coverage,
        ),
        row(
            "Aviso de sublimite a partir de",
            v.sublimit_alert_from.to_string(),
            s.sublimit_alert_from,
        ),
        row(
            "Vendas com alíquota reduzida",
            match v.reduced_sales.full_rate_share() {
                Ok(full_rate) if full_rate < Fraction::ONE => full_rate.complement().to_string(),
                _ => "Nenhuma".to_owned(),
            },
            s.reduced_sales,
        ),
        row(
            "Saldo credor da CBS e do IBS",
            match v.credit_balance {
                CreditBalance::CountAsGain => "Conta como ganho",
                CreditBalance::Ignore => "Fica fora do resultado",
            }
            .to_owned(),
            s.credit_balance,
        ),
    ]);
    rows
}

fn rules(r: &ComparisonReport<'_>) -> String {
    let validation = match r.rules.validation {
        Some((by, on)) => format!("validada por {by} em {}", day(on)),
        None => "ainda não validada por um contador na data do cálculo".to_owned(),
    };
    format!(
        "Versão {}, {validation}. Fonte: {}",
        r.rules.version, r.rules.legal_source
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn formats_cnpj_including_the_alphanumeric_one() {
        assert_eq!(cnpj("12345678000199"), "12.345.678/0001-99");
        assert_eq!(cnpj("12ABC34501DE35"), "12.ABC.345/01DE-35");
        assert_eq!(cnpj(" 123 "), "123");
    }

    #[test]
    fn counts_agree_in_number_and_group_thousands() {
        assert_eq!(count(1, "nota", "notas"), "1 nota");
        assert_eq!(count(0, "nota", "notas"), "0 notas");
        assert_eq!(count(1_234_567, "nota", "notas"), "1.234.567 notas");
    }

    #[test]
    fn groups_months_in_a_row() {
        let list = |months: &[(u16, u8)]| {
            let months: Vec<_> = months
                .iter()
                .map(|(y, m)| YearMonth::new(*y, *m).expect("month"))
                .collect();
            month_list(&months)
        };
        assert_eq!(list(&[(2027, 5)]), "05/2027");
        assert_eq!(list(&[(2026, 12), (2027, 1)]), "12/2026 a 01/2027");
        assert_eq!(
            list(&[(2026, 3), (2026, 5), (2026, 6), (2026, 9)]),
            "03/2026, 05/2026 a 06/2026 e 09/2026"
        );
        assert_eq!(list(&[]), "");
    }

    #[test]
    fn scale_covers_the_three_break_even_cases() {
        let share = |p| Fraction::from_percent(p).expect("fraction");
        let usual = scale(share(dec!(10)), Some(share(dec!(26.348))));
        assert_eq!(usual.share, "10");
        assert_eq!(usual.break_even.as_deref(), Some("26.35"));
        assert!(usual.text.ends_with("acima de 26,35%."));

        let never = scale(share(dec!(10)), None);
        assert_eq!(never.break_even, None);
        assert!(never.text.contains("não compensaria"));

        let always = scale(share(dec!(10)), Some(Fraction::ZERO));
        assert_eq!(always.break_even, None);
        assert!(always.text.contains("qualquer divisão"));
    }
}
