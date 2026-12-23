use rust_decimal::Decimal;
use thiserror::Error;

use crate::rules::Annex;
use crate::values::Money;

/// Calculation errors. Each variant has a stable code that the API returns to clients.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CalcError {
    #[error("rate out of the 0..=1 range: {0}")]
    RateOutOfRange(Decimal),

    #[error("fraction out of the 0..=1 range: {0}")]
    FractionOutOfRange(Decimal),

    #[error("no rule registered for annex {annex:?}")]
    MissingRule { annex: Annex },

    #[error("RBT12 of {0} is above the annex's last bracket")]
    Rbt12AboveBrackets(Money),

    #[error("field {field} cannot be negative")]
    NegativeValue { field: &'static str },

    #[error("there are no sales in the period")]
    NoSales,

    #[error("annex {annex:?}, bracket {bracket}: the rules have no ICMS/ISS share of the DAS")]
    MissingIcmsIssShare { annex: Annex, bracket: u8 },

    #[error("invalid setting {field}: {reason}")]
    InvalidSetting { field: &'static str, reason: String },
}

impl CalcError {
    /// Stable code, used in the API's 422 response.
    pub fn code(&self) -> &'static str {
        match self {
            CalcError::RateOutOfRange(_) => "RATE_OUT_OF_RANGE",
            CalcError::FractionOutOfRange(_) => "FRACTION_OUT_OF_RANGE",
            CalcError::MissingRule { .. } => "MISSING_RULE",
            CalcError::Rbt12AboveBrackets(_) => "RBT12_ABOVE_BRACKETS",
            CalcError::NegativeValue { .. } => "NEGATIVE_VALUE",
            CalcError::NoSales => "NO_SALES",
            CalcError::MissingIcmsIssShare { .. } => "MISSING_ICMS_ISS_SHARE",
            CalcError::InvalidSetting { .. } => "INVALID_SETTING",
        }
    }
}
