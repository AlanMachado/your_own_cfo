//! Renders the reference case and checks what does not depend on looking at the page.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use chrono::NaiveDate;
use engine::{
    AggregationSummary, Annex, Apportionment, Comparison, ComparisonInput, ComparisonWarning,
    Confidence, ConfidenceReason, CreditBalance, Fraction, HybridBase, Money, PeriodLength,
    RateReduction, Rbt12Source, ReducedSales, ResolvedSettings, Rules, SaleCfop, SaleCfops,
    Settings, SettingsOverride, SimplesBracket, SimplesRegime, TaxRate, TestPeriodCredit,
    YearMonth, compare,
};
use report::{ComparisonReport, ReportDecision, ReportRules, comparison_pdf};
use rust_decimal_macros::dec;

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
}

fn pct(v: rust_decimal::Decimal) -> Fraction {
    Fraction::from_percent(v).expect("fraction")
}

fn rate(v: rust_decimal::Decimal) -> TaxRate {
    TaxRate::from_percent(v).expect("rate")
}

fn rules() -> Rules {
    Rules {
        version: "2027.1".into(),
        effective_from: "2027-03-01".into(),
        cbs_rate: rate(dec!(10.4)),
        ibs_rate: rate(dec!(0.1)),
        revenue_sublimit: Some(Money::new(dec!(3600000))),
        rate_reductions: BTreeMap::from([
            (RateReduction::RegulatedProfessions, pct(dec!(30))),
            (RateReduction::EssentialItems, pct(dec!(60))),
            (RateReduction::ZeroRated, Fraction::ONE),
        ]),
        brackets: vec![SimplesBracket {
            annex: Annex::I,
            number: 1,
            rbt12_limit: Money::new(dec!(180000)),
            nominal_rate: rate(dec!(4)),
            deduction: Money::ZERO,
            apportionment: Apportionment {
                cbs: pct(dec!(15.33)),
                ibs: pct(dec!(0.17)),
                icms_iss: Some(pct(dec!(34))),
            },
            iss_cap: None,
        }],
    }
}

struct Case {
    input: ComparisonInput,
    settings: ResolvedSettings,
    comparison: Comparison,
    summary: AggregationSummary,
}

/// The requirements' reference case, half of it sold to companies.
fn reference_case() -> Case {
    let input = ComparisonInput {
        period: PeriodLength::Months(NonZeroU32::MIN),
        empty_months: Vec::new(),
        annex: Annex::I,
        rbt12: Money::new(dec!(120000)),
        rbt12_source: Rbt12Source::Entered,
        rbt12_empty_months: Vec::new(),
        sales_to_individuals: Money::new(dec!(5000)),
        sales_to_standard_regime: Money::new(dec!(5000)),
        sales_to_simples: Money::ZERO,
        export_sales: Money::ZERO,
        purchases_with_credit: Money::new(dec!(6000)),
        cbs_ibs_credits: Money::new(dec!(630)),
        purchases_without_credit: Money::ZERO,
        classified_fraction: Fraction::ONE,
    };
    let comparison = compare(&input, &rules(), &Settings::default()).expect("computes");
    let none = SettingsOverride::default();
    Case {
        input,
        settings: ResolvedSettings::resolve(&none, &none),
        comparison,
        summary: AggregationSummary::default(),
    }
}

fn report(case: &Case) -> ComparisonReport<'_> {
    ComparisonReport {
        office: "Escritório Exemplo",
        company: "Padaria Exemplo Ltda",
        cnpj: "12345678000199",
        calculation_id: "00000000-0000-0000-0000-000000000001",
        engine_version: "0.8.0",
        calculated_on: date(2027, 3, 10),
        period: (date(2027, 1, 1), date(2027, 1, 31)),
        semester: (date(2027, 7, 1), date(2027, 12, 31)),
        rbt12_invoices: None,
        activity_started_on: None,
        input: &case.input,
        summary: &case.summary,
        settings: &case.settings,
        comparison: &case.comparison,
        rules: ReportRules {
            version: "2027.1",
            legal_source: "Anexos I a V, 2027 e 2028: Resolução CGSN 196/2026. CBS de 10,4% e IBS \
                           de 0,1%: Resolução do Senado 61/2026 e LC 214/2025, arts. 344 e 347. \
                           Sublimite de R$ 3.600.000,00: Resolução CGSN 140/2018, art. 9º, com a \
                           redação da Resolução CGSN 190/2026. Início em 01/03/2027: ADIs 8053 e \
                           8071 do STF, pendentes de referendo.",
            revenue_sublimit: Some(Money::new(dec!(3600000))),
            validation: Some(("Ana Contadora", date(2027, 1, 5))),
        },
        decision: Some(ReportDecision {
            regime: SimplesRegime::Hybrid,
            decided_by: "Ana Contadora",
            decided_on: date(2027, 3, 12),
            reason: "metade das vendas vai para empresas",
        }),
    }
}

/// Saves the PDF in `REPORT_SAMPLE_DIR`, when set, to look at the pages after changing the
/// template.
fn save_sample(name: &str, pdf: &[u8]) {
    if let Ok(dir) = std::env::var("REPORT_SAMPLE_DIR") {
        std::fs::write(std::path::Path::new(&dir).join(name), pdf).expect("writes the sample");
    }
}

/// Page count from the page tree, which typst-pdf writes uncompressed.
fn pages(pdf: &[u8]) -> usize {
    let text = String::from_utf8_lossy(pdf);
    text.matches("/Type/Page").count() - text.matches("/Type/Pages").count()
}

#[test]
fn the_same_calculation_gives_the_same_bytes() {
    let case = reference_case();
    let first = comparison_pdf(&report(&case)).expect("renders");
    save_sample("simple.pdf", &first);
    assert!(first.starts_with(b"%PDF-"));
    assert_eq!(pages(&first), 2);
    let second = comparison_pdf(&report(&case)).expect("renders again");
    assert!(first == second, "the PDF changed between two renders");
}

#[test]
fn a_different_decision_gives_another_document() {
    let case = reference_case();
    let with_decision = comparison_pdf(&report(&case)).expect("renders");
    let without = ComparisonReport {
        decision: None,
        ..report(&case)
    };
    assert!(with_decision != comparison_pdf(&without).expect("renders"));
}

/// Names and reasons are typed by people: typst syntax in them is only text.
#[test]
fn typed_text_is_never_run_as_template_code() {
    let case = reference_case();
    let hostile = "#read(\"/etc/passwd\") $x$ *b* #panic(\"boom\") <a> @b `c` \\ \"d\"";
    let mut r = report(&case);
    r.company = hostile;
    r.office = hostile;
    r.decision = Some(ReportDecision {
        regime: SimplesRegime::Pure,
        decided_by: hostile,
        decided_on: date(2027, 3, 12),
        reason: hostile,
    });
    comparison_pdf(&r).expect("renders as plain text");
}

/// The longest report: every caution, optional line and non-default criterion at once.
#[test]
fn renders_every_optional_part() {
    let mut case = reference_case();
    let reduced_sales = ReducedSales::new([
        (RateReduction::RegulatedProfessions, pct(dec!(12.5))),
        (RateReduction::EssentialItems, pct(dec!(37.5))),
        (RateReduction::ZeroRated, pct(dec!(20))),
    ])
    .expect("up to 100%");
    case.input.cbs_ibs_credits = Money::new(dec!(1630));
    case.input.export_sales = Money::new(dec!(84250.90));
    let settings = Settings {
        reduced_sales: reduced_sales.clone(),
        credit_balance: CreditBalance::Ignore,
        ..Settings::default()
    };
    case.comparison = compare(&case.input, &rules(), &settings).expect("computes");
    case.comparison.confidence = Confidence::Low;
    case.comparison.confidence_reasons = vec![
        ConfidenceReason::ManyUnclassifiedSales,
        ConfidenceReason::NearBreakEven,
        ConfidenceReason::ShortPeriod,
        ConfidenceReason::EmptyMonths,
        ConfidenceReason::IncompleteRbt12,
    ];
    let month = |m| YearMonth::new(2026, m).expect("month");
    case.input.empty_months = vec![month(9), month(11), month(12)];
    case.input.rbt12_empty_months = case.input.empty_months.clone();
    case.comparison.warnings = vec![
        ComparisonWarning::NearSublimit,
        ComparisonWarning::CreditBalance,
        ComparisonWarning::ExportSales,
    ];
    case.comparison.effective_rate.iss_capped = true;
    case.summary = AggregationSummary {
        sales_count: 1240,
        sales_to_individuals_count: 800,
        sales_to_standard_regime_count: 400,
        sales_to_simples_count: 40,
        assumed_standard_count: 395,
        purchases_with_credit_count: 212,
        purchases_without_credit_count: 31,
        standard_suppliers_without_tax_count: 12,
        simples_suppliers_without_tax_count: 31,
        converted_credits: Money::new(dec!(410.25)),
        estimated_credits: Money::new(dec!(98.10)),
        ..AggregationSummary::default()
    };
    let company = SettingsOverride {
        hybrid_base: Some(HybridBase::ExcludingIcmsIss),
        sale_cfops: Some(SaleCfops::Only(
            ["5101", "5102", "5405", "6102", "6108"]
                .into_iter()
                .map(|c| SaleCfop::try_from(c.to_owned()).expect("CFOP"))
                .collect(),
        )),
        test_period_credit: Some(TestPeriodCredit::ConvertAndEstimate),
        simples_supplier_credit_rate: Some(rate(dec!(1.5))),
        minimum_annual_gain: Some(Money::new(dec!(1200))),
        reduced_sales: Some(reduced_sales),
        credit_balance: Some(CreditBalance::Ignore),
        ..SettingsOverride::default()
    };
    case.settings = ResolvedSettings::resolve(&SettingsOverride::default(), &company);
    case.input.rbt12 = Money::new(dec!(3120000));
    case.input.rbt12_source = Rbt12Source::Proportional {
        revenue: Money::new(dec!(1300000)),
        period: PeriodLength::Months(NonZeroU32::new(5).expect("not zero")),
    };
    let mut r = report(&case);
    r.company = "Comércio e Distribuição de Alimentos Irmãos Exemplo Ltda";
    r.rules.validation = None;
    r.rbt12_invoices = Some(1240);
    r.activity_started_on = Some(date(2026, 8, 17));
    r.decision = Some(ReportDecision {
        regime: SimplesRegime::Pure,
        decided_by: "Ana Contadora, CRC 00000",
        decided_on: date(2027, 3, 12),
        reason: "a empresa prefere esperar mais um semestre de notas antes de mudar, porque dois \
                 clientes grandes ainda não confirmaram os pedidos",
    });
    let pdf = comparison_pdf(&r).expect("renders");
    save_sample("full.pdf", &pdf);
    // RF-06: a third page only when everything comes together, as here.
    assert!(pages(&pdf) <= 3, "{} pages", pages(&pdf));
}
