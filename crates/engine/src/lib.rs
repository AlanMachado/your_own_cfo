//! your_own_cfo calculation engine.
//!
//! A pure library: no database, network, disk or clock access. Legal rules and inputs
//! come in as data; results come out with a calculation trace.
//! Business rules cited as RN-xx are defined in the Phase 1 requirements document.

pub mod aggregation;
pub mod calendar;
pub mod comparison;
pub mod error;
pub mod rules;
pub mod settings;
pub mod simples;
pub mod trace;
pub mod values;

pub use aggregation::{
    Aggregation, AggregationSummary, Buyer, CompanyProfile, Period, PeriodInvoices, Purchase, Sale,
    aggregate,
};
pub use calendar::YearMonth;
pub use comparison::{
    Comparison, ComparisonInput, ComparisonWarning, Confidence, ConfidenceReason, PeriodLength,
    Rbt12Source, RecommendationReason, RegimeResult, SalesAtRate, Scenario, SensitivityPoint,
    SimplesRegime, compare,
};
pub use error::CalcError;
pub use rules::{Annex, Apportionment, CbsIbsRates, IssCap, RateReduction, Rules, SimplesBracket};
pub use settings::{
    CreditBalance, HybridBase, ReducedSales, ResolvedSettings, SaleCfop, SaleCfops, SettingSource,
    SettingSources, Settings, SettingsOverride, TestPeriodCredit,
};
pub use simples::{EffectiveRate, effective_rate};
pub use trace::CalcStep;
pub use values::{Fraction, Money, TaxRate};

/// Engine version, stored with every calculation (RN-13).
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
