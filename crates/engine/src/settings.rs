//! What the accountant decides for each client (RN-14).
//!
//! The law is not here: rates, brackets and dates come from [`Rules`](crate::Rules) and are the
//! same for everyone. A setting is a closed choice between interpretations or business
//! criteria, never a free formula, so every option is covered by tests.
//!
//! Each value comes from the first layer that defines it: company, office, system default.

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::CalcError;
use crate::rules::RateReduction;
use crate::values::{Fraction, Money, TaxRate};

/// Whether the ICMS and ISS paid inside the DAS leave the hybrid regime's CBS and IBS base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HybridBase {
    /// CBS and IBS apply to the whole amount of the operation.
    #[default]
    FullAmount,
    /// The ICMS and ISS shares of the DAS are taken out of the base first.
    ExcludingIcmsIss,
}

/// How to treat purchases issued while CBS and IBS were only being tested.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestPeriodCredit {
    /// Use the test amounts as they are. Understates the credit about ten times.
    AsShown,
    /// Bring the test amounts to the rates in force; no tax shown means no credit.
    #[default]
    Convert,
    /// Convert, and estimate the credit of invoices that do not mention CBS and IBS.
    ConvertAndEstimate,
}

/// Outbound CFOP: four digits, starting with 5 (same state), 6 (other state) or 7 (abroad).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SaleCfop(String);

impl SaleCfop {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SaleCfop {
    type Error = CalcError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let valid = value.len() == 4
            && value.bytes().all(|b| b.is_ascii_digit())
            && matches!(value.as_bytes()[0], b'5'..=b'7');
        if valid {
            Ok(SaleCfop(value))
        } else {
            Err(CalcError::InvalidSetting {
                field: "sale_cfops",
                reason: format!("{value:?} is not a four-digit outbound CFOP"),
            })
        }
    }
}

impl From<SaleCfop> for String {
    fn from(cfop: SaleCfop) -> String {
        cfop.0
    }
}

/// Which CFOPs count as a sale, on invoices the company issues.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaleCfops {
    #[default]
    All,
    Only(BTreeSet<SaleCfop>),
}

impl SaleCfops {
    pub fn allows(&self, cfop: &str) -> bool {
        match self {
            SaleCfops::All => true,
            SaleCfops::Only(allowed) => allowed.iter().any(|c| c.as_str() == cfop),
        }
    }
}

/// How much of the domestic revenue is sold under each rate reduction. The rest pays the full
/// CBS and IBS rates. The same split is assumed for consumers and for companies.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReducedSales(BTreeMap<RateReduction, Fraction>);

impl ReducedSales {
    /// Refuses shares that add up to more than all the sales, and the same reduction twice.
    pub fn new(
        shares: impl IntoIterator<Item = (RateReduction, Fraction)>,
    ) -> Result<Self, CalcError> {
        let mut map = BTreeMap::new();
        for (reduction, share) in shares {
            if map.insert(reduction, share).is_some() {
                return Err(Self::invalid(format!(
                    "{} appears twice",
                    reduction.as_str()
                )));
            }
        }
        let reduced = ReducedSales(map);
        reduced.full_rate_share()?;
        Ok(reduced)
    }

    pub fn iter(&self) -> impl Iterator<Item = (RateReduction, Fraction)> + '_ {
        self.0.iter().map(|(reduction, share)| (*reduction, *share))
    }

    /// Share of the sales without any reduction.
    pub fn full_rate_share(&self) -> Result<Fraction, CalcError> {
        let reduced: Decimal = self.0.values().map(|share| share.value()).sum();
        Fraction::new(Decimal::ONE - reduced)
            .map_err(|_| Self::invalid("the shares add up to more than 100%".into()))
    }

    fn invalid(reason: String) -> CalcError {
        CalcError::InvalidSetting {
            field: "reduced_sales",
            reason,
        }
    }
}

/// What to do with CBS and IBS credits above what the hybrid regime owes in the period. The law
/// lets the company offset them later or ask for a refund, which takes 30 to 180 days
/// (LC 214/2025, art. 39).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CreditBalance {
    /// Counts in full, as money the company gets.
    #[default]
    CountAsGain,
    /// Left out of the hybrid result: the tax owed stops at zero.
    Ignore,
}

/// Every setting with its final value, as used by a calculation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub hybrid_base: HybridBase,
    pub sale_cfops: SaleCfops,
    pub test_period_credit: TestPeriodCredit,
    /// Credit assumed for Simples suppliers' test-period invoices, over the invoice total.
    /// Only used by [`TestPeriodCredit::ConvertAndEstimate`].
    pub simples_supplier_credit_rate: TaxRate,
    /// Smallest yearly gain that justifies recommending the hybrid regime.
    pub minimum_annual_gain: Money,
    /// Smallest share of the RBT12 typed by the accountant that the period's sales, brought
    /// to a year, must reach. Below it, invoices are probably missing (RN-10).
    pub minimum_sales_coverage: Fraction,
    /// RBT12 from which the accountant wants to be warned that the revenue sublimit is near.
    /// The sublimit itself is law and comes from the rules.
    pub sublimit_alert_from: Money,
    pub reduced_sales: ReducedSales,
    pub credit_balance: CreditBalance,
}

/// R$ 3 million, the accountant's answer for companies close to the R$ 3.6 million sublimit.
const DEFAULT_SUBLIMIT_ALERT: Decimal = Decimal::from_parts(3_000_000, 0, 0, false, 0);

impl Default for Settings {
    fn default() -> Self {
        Settings {
            hybrid_base: HybridBase::default(),
            sale_cfops: SaleCfops::default(),
            test_period_credit: TestPeriodCredit::default(),
            simples_supplier_credit_rate: TaxRate::ZERO,
            minimum_annual_gain: Money::ZERO,
            minimum_sales_coverage: Fraction::percent(70),
            sublimit_alert_from: Money::new(DEFAULT_SUBLIMIT_ALERT),
            reduced_sales: ReducedSales::default(),
            credit_balance: CreditBalance::default(),
        }
    }
}

/// The choices made at one layer. `None` inherits from the layer above.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettingsOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hybrid_base: Option<HybridBase>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sale_cfops: Option<SaleCfops>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test_period_credit: Option<TestPeriodCredit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simples_supplier_credit_rate: Option<TaxRate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_annual_gain: Option<Money>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_sales_coverage: Option<Fraction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sublimit_alert_from: Option<Money>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduced_sales: Option<ReducedSales>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_balance: Option<CreditBalance>,
}

impl SettingsOverride {
    /// Replaces the choices that `newer` makes and keeps the others.
    pub fn merge(&mut self, newer: SettingsOverride) {
        fn replace<T>(current: &mut Option<T>, newer: Option<T>) {
            if newer.is_some() {
                *current = newer;
            }
        }
        replace(&mut self.hybrid_base, newer.hybrid_base);
        replace(&mut self.sale_cfops, newer.sale_cfops);
        replace(&mut self.test_period_credit, newer.test_period_credit);
        replace(
            &mut self.simples_supplier_credit_rate,
            newer.simples_supplier_credit_rate,
        );
        replace(&mut self.minimum_annual_gain, newer.minimum_annual_gain);
        replace(
            &mut self.minimum_sales_coverage,
            newer.minimum_sales_coverage,
        );
        replace(&mut self.sublimit_alert_from, newer.sublimit_alert_from);
        replace(&mut self.reduced_sales, newer.reduced_sales);
        replace(&mut self.credit_balance, newer.credit_balance);
    }

    /// Checks what the types alone cannot guarantee.
    pub fn validate(&self) -> Result<(), CalcError> {
        if let Some(SaleCfops::Only(allowed)) = &self.sale_cfops
            && allowed.is_empty()
        {
            return Err(CalcError::InvalidSetting {
                field: "sale_cfops",
                reason: "the list is empty, so no invoice would count as a sale".into(),
            });
        }
        if let Some(gain) = self.minimum_annual_gain {
            gain.ensure_non_negative("minimum_annual_gain")?;
        }
        if let Some(amount) = self.sublimit_alert_from {
            amount.ensure_non_negative("sublimit_alert_from")?;
        }
        if let Some(reduced) = &self.reduced_sales {
            reduced.full_rate_share()?;
        }
        Ok(())
    }
}

/// Layer that defined a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingSource {
    System,
    Office,
    Company,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingSources {
    pub hybrid_base: SettingSource,
    pub sale_cfops: SettingSource,
    pub test_period_credit: SettingSource,
    pub simples_supplier_credit_rate: SettingSource,
    pub minimum_annual_gain: SettingSource,
    pub minimum_sales_coverage: SettingSource,
    pub sublimit_alert_from: SettingSource,
    pub reduced_sales: SettingSource,
    pub credit_balance: SettingSource,
}

/// The settings a company ends up with, and where each one came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSettings {
    pub values: Settings,
    pub sources: SettingSources,
}

impl ResolvedSettings {
    pub fn resolve(office: &SettingsOverride, company: &SettingsOverride) -> Self {
        fn pick<T: Clone>(
            company: &Option<T>,
            office: &Option<T>,
            system: T,
        ) -> (T, SettingSource) {
            match (company, office) {
                (Some(value), _) => (value.clone(), SettingSource::Company),
                (None, Some(value)) => (value.clone(), SettingSource::Office),
                (None, None) => (system, SettingSource::System),
            }
        }
        let system = Settings::default();
        let (hybrid_base, hybrid_base_source) = pick(
            &company.hybrid_base,
            &office.hybrid_base,
            system.hybrid_base,
        );
        let (sale_cfops, sale_cfops_source) =
            pick(&company.sale_cfops, &office.sale_cfops, system.sale_cfops);
        let (test_period_credit, test_period_credit_source) = pick(
            &company.test_period_credit,
            &office.test_period_credit,
            system.test_period_credit,
        );
        let (simples_supplier_credit_rate, simples_supplier_credit_rate_source) = pick(
            &company.simples_supplier_credit_rate,
            &office.simples_supplier_credit_rate,
            system.simples_supplier_credit_rate,
        );
        let (minimum_annual_gain, minimum_annual_gain_source) = pick(
            &company.minimum_annual_gain,
            &office.minimum_annual_gain,
            system.minimum_annual_gain,
        );
        let (minimum_sales_coverage, minimum_sales_coverage_source) = pick(
            &company.minimum_sales_coverage,
            &office.minimum_sales_coverage,
            system.minimum_sales_coverage,
        );
        let (sublimit_alert_from, sublimit_alert_from_source) = pick(
            &company.sublimit_alert_from,
            &office.sublimit_alert_from,
            system.sublimit_alert_from,
        );
        let (reduced_sales, reduced_sales_source) = pick(
            &company.reduced_sales,
            &office.reduced_sales,
            system.reduced_sales,
        );
        let (credit_balance, credit_balance_source) = pick(
            &company.credit_balance,
            &office.credit_balance,
            system.credit_balance,
        );
        ResolvedSettings {
            values: Settings {
                hybrid_base,
                sale_cfops,
                test_period_credit,
                simples_supplier_credit_rate,
                minimum_annual_gain,
                minimum_sales_coverage,
                sublimit_alert_from,
                reduced_sales,
                credit_balance,
            },
            sources: SettingSources {
                hybrid_base: hybrid_base_source,
                sale_cfops: sale_cfops_source,
                test_period_credit: test_period_credit_source,
                simples_supplier_credit_rate: simples_supplier_credit_rate_source,
                minimum_annual_gain: minimum_annual_gain_source,
                minimum_sales_coverage: minimum_sales_coverage_source,
                sublimit_alert_from: sublimit_alert_from_source,
                reduced_sales: reduced_sales_source,
                credit_balance: credit_balance_source,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    fn cfops(list: &[&str]) -> SaleCfops {
        SaleCfops::Only(
            list.iter()
                .map(|c| SaleCfop::try_from((*c).to_owned()).expect("valid CFOP"))
                .collect(),
        )
    }

    #[test]
    fn each_setting_comes_from_the_closest_layer() {
        let office = SettingsOverride {
            sale_cfops: Some(cfops(&["5102"])),
            minimum_annual_gain: Some(Money::new(dec!(1200))),
            ..SettingsOverride::default()
        };
        let company = SettingsOverride {
            // A company can go back to "all" even when the office has a list.
            sale_cfops: Some(SaleCfops::All),
            ..SettingsOverride::default()
        };

        let resolved = ResolvedSettings::resolve(&office, &company);

        assert_eq!(resolved.values.sale_cfops, SaleCfops::All);
        assert_eq!(resolved.sources.sale_cfops, SettingSource::Company);
        assert_eq!(resolved.values.minimum_annual_gain, Money::new(dec!(1200)));
        assert_eq!(resolved.sources.minimum_annual_gain, SettingSource::Office);
        assert_eq!(resolved.values.hybrid_base, HybridBase::FullAmount);
        assert_eq!(resolved.sources.hybrid_base, SettingSource::System);
    }

    #[test]
    fn merge_changes_only_what_is_given() {
        let mut current = SettingsOverride {
            hybrid_base: Some(HybridBase::ExcludingIcmsIss),
            minimum_annual_gain: Some(Money::new(dec!(100))),
            ..SettingsOverride::default()
        };
        current.merge(SettingsOverride {
            minimum_annual_gain: Some(Money::new(dec!(200))),
            sale_cfops: Some(SaleCfops::All),
            ..SettingsOverride::default()
        });
        assert_eq!(current.hybrid_base, Some(HybridBase::ExcludingIcmsIss));
        assert_eq!(current.minimum_annual_gain, Some(Money::new(dec!(200))));
        assert_eq!(current.sale_cfops, Some(SaleCfops::All));
        assert_eq!(current.test_period_credit, None);
    }

    #[test]
    fn json_round_trip_keeps_only_what_was_chosen() {
        let chosen = SettingsOverride {
            hybrid_base: Some(HybridBase::ExcludingIcmsIss),
            sale_cfops: Some(cfops(&["6102", "5102"])),
            simples_supplier_credit_rate: Some(TaxRate::new(dec!(0.012)).expect("rate")),
            ..SettingsOverride::default()
        };
        let json = serde_json::to_value(&chosen).expect("serializes");
        assert_eq!(
            json,
            serde_json::json!({
                "hybrid_base": "excluding_icms_iss",
                "sale_cfops": { "only": ["5102", "6102"] },
                "simples_supplier_credit_rate": "0.012",
            })
        );
        let back: SettingsOverride = serde_json::from_value(json).expect("deserializes");
        assert_eq!(back, chosen);
    }

    #[test]
    fn rejects_unknown_fields_and_invalid_values() {
        for json in [
            r#"{"cbs_rate":"0.05"}"#,
            r#"{"hybrid_base":"something_else"}"#,
            r#"{"sale_cfops":{"only":["1102"]}}"#,
            r#"{"sale_cfops":{"only":["5.102"]}}"#,
            r#"{"simples_supplier_credit_rate":"2"}"#,
            r#"{"minimum_sales_coverage":"70"}"#,
        ] {
            assert!(
                serde_json::from_str::<SettingsOverride>(json).is_err(),
                "{json}"
            );
        }
        let empty_list = SettingsOverride {
            sale_cfops: Some(cfops(&[])),
            ..SettingsOverride::default()
        };
        assert_eq!(
            empty_list.validate().expect_err("empty list").code(),
            "INVALID_SETTING"
        );
        let negative = SettingsOverride {
            minimum_annual_gain: Some(Money::new(dec!(-1))),
            ..SettingsOverride::default()
        };
        assert_eq!(
            negative.validate().expect_err("negative gain").code(),
            "NEGATIVE_VALUE"
        );
        let negative = SettingsOverride {
            sublimit_alert_from: Some(Money::new(dec!(-1))),
            ..SettingsOverride::default()
        };
        assert_eq!(
            negative.validate().expect_err("negative amount").code(),
            "NEGATIVE_VALUE"
        );
    }
}
