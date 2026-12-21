//! your_own_cfo calculation engine.
//!
//! A pure library: no database, network, disk or clock access. Legal rules and inputs
//! come in as data; results come out with a calculation trace.
//! Business rules cited as RN-xx are defined in the Phase 1 requirements document.

pub mod aggregation;
pub mod comparison;
pub mod error;
pub mod rules;
pub mod simples;
pub mod trace;
pub mod values;

pub use aggregation::{
    Aggregation, AggregationSummary, Buyer, PeriodInvoices, Purchase, Sale, aggregate,
};
pub use comparison::{
    Comparison, ComparisonInput, Confidence, RegimeResult, Scenario, SimplesRegime, compare,
};
pub use error::CalcError;
pub use rules::{Annex, Apportionment, Rules, SimplesBracket};
pub use simples::{EffectiveRate, effective_rate};
pub use trace::CalcStep;
pub use values::{Fraction, Money, TaxRate};

/// Engine version, stored with every calculation (RN-13).
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
