//! Engine value types. None of them uses floating point.
//!
//! Only tax-meaningful operations exist:
//! `Money × TaxRate`, `Money × Fraction`, `Money ± Money`.
//! `Money × Money` does not exist and does not compile.

use std::fmt;
use std::iter::Sum;
use std::num::NonZeroU32;
use std::ops::{Add, Mul, Neg, Sub};

use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

use crate::error::CalcError;

/// An amount in Brazilian reais. Keeps full precision; rounds only when
/// [`Money::rounded`] is called (RN-01).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Money(Decimal);

impl Money {
    pub const ZERO: Money = Money(Decimal::ZERO);

    pub fn new(value: Decimal) -> Self {
        Money(value)
    }

    pub fn value(self) -> Decimal {
        self.0
    }

    /// Two decimal places, half away from zero (RN-01).
    pub fn rounded(self) -> Self {
        Money(
            self.0
                .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero),
        )
    }

    pub fn is_negative(self) -> bool {
        self.0 < Decimal::ZERO
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }

    /// Removes a tax charged on top from an amount that already includes it:
    /// `amount ÷ (1 + rate)`.
    pub fn excluding_tax_on_top(self, rate: TaxRate) -> Self {
        Money(self.0 / (Decimal::ONE + rate.value()))
    }

    /// Share of `total` that this amount represents. `None` when the total is zero.
    pub fn fraction_of(self, total: Money) -> Option<Fraction> {
        if total.0.is_zero() {
            return None;
        }
        Fraction::new(self.0 / total.0).ok()
    }

    /// `amount × to ÷ from`: the same tax at another rate. `None` when `from` is zero.
    pub fn at_rate(self, from: TaxRate, to: TaxRate) -> Option<Self> {
        (self.0 * to.0).checked_div(from.0).map(Money)
    }

    /// `amount × numerator ÷ denominator`, for proportions of time.
    pub fn prorated(self, numerator: u32, denominator: NonZeroU32) -> Self {
        Money(self.0 * Decimal::from(numerator) / Decimal::from(denominator.get()))
    }

    /// Error if the amount is negative; used to validate inputs.
    pub fn ensure_non_negative(self, field: &'static str) -> Result<Self, CalcError> {
        if self.is_negative() {
            Err(CalcError::NegativeValue { field })
        } else {
            Ok(self)
        }
    }
}

impl Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        Money(self.0 + other.0)
    }
}

impl Sub for Money {
    type Output = Money;
    fn sub(self, other: Money) -> Money {
        Money(self.0 - other.0)
    }
}

impl Neg for Money {
    type Output = Money;
    fn neg(self) -> Money {
        Money(-self.0)
    }
}

impl Mul<TaxRate> for Money {
    type Output = Money;
    fn mul(self, rate: TaxRate) -> Money {
        Money(self.0 * rate.0)
    }
}

impl Mul<Fraction> for Money {
    type Output = Money;
    fn mul(self, fraction: Fraction) -> Money {
        Money(self.0 * fraction.0)
    }
}

impl Sum for Money {
    fn sum<I: Iterator<Item = Money>>(iter: I) -> Money {
        iter.fold(Money::ZERO, |a, b| a + b)
    }
}

/// Brazilian display format, shown to accountants: `R$ 1.234,56`.
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rounded = self.rounded().0;
        let negative = rounded < Decimal::ZERO;
        let text = format!("{:.2}", rounded.abs());
        let (integer, cents) = text.split_once('.').unwrap_or((text.as_str(), "00"));
        let mut grouped = String::new();
        for (i, c) in integer.chars().enumerate() {
            if i > 0 && (integer.len() - i) % 3 == 0 {
                grouped.push('.');
            }
            grouped.push(c);
        }
        let sign = if negative { "-" } else { "" };
        write!(f, "{sign}R$ {grouped},{cents}")
    }
}

/// Tax rate between 0 and 1 (`0.104` = 10.4%).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "Decimal", into = "Decimal")]
pub struct TaxRate(Decimal);

impl TaxRate {
    pub const ZERO: TaxRate = TaxRate(Decimal::ZERO);

    pub fn new(value: Decimal) -> Result<Self, CalcError> {
        if value < Decimal::ZERO || value > Decimal::ONE {
            return Err(CalcError::RateOutOfRange(value));
        }
        Ok(TaxRate(value))
    }

    /// From a percentage: `from_percent(dec!(10.4))` = 10.4%.
    pub fn from_percent(percent: Decimal) -> Result<Self, CalcError> {
        TaxRate::new(percent / Decimal::ONE_HUNDRED)
    }

    pub fn value(self) -> Decimal {
        self.0
    }

    pub fn checked_add(self, other: TaxRate) -> Result<Self, CalcError> {
        TaxRate::new(self.0 + other.0)
    }
}

impl TryFrom<Decimal> for TaxRate {
    type Error = CalcError;
    fn try_from(value: Decimal) -> Result<Self, Self::Error> {
        TaxRate::new(value)
    }
}

impl From<TaxRate> for Decimal {
    fn from(rate: TaxRate) -> Decimal {
        rate.0
    }
}

/// A rate applied to a fraction is still a rate (e.g. effective rate × apportionment share).
impl Mul<Fraction> for TaxRate {
    type Output = TaxRate;
    fn mul(self, fraction: Fraction) -> TaxRate {
        TaxRate(self.0 * fraction.0)
    }
}

/// Brazilian display format: `10,4%`. Shows up to four decimal places; an effective rate can
/// have many more, and the calculation uses them all.
impl fmt::Display for TaxRate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pct = (self.0 * Decimal::ONE_HUNDRED)
            .round_dp_with_strategy(4, RoundingStrategy::MidpointAwayFromZero)
            .normalize();
        write!(f, "{}%", pct.to_string().replace('.', ","))
    }
}

/// Part of a whole, between 0 and 1: apportionment share, B2B share of sales, break-even point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "Decimal", into = "Decimal")]
pub struct Fraction(Decimal);

impl Fraction {
    pub const ZERO: Fraction = Fraction(Decimal::ZERO);
    pub const ONE: Fraction = Fraction(Decimal::ONE);

    /// A whole percentage known when compiling; fails to compile above 100.
    pub const fn percent(percent: u32) -> Self {
        assert!(percent <= 100, "a fraction goes up to 100%");
        Fraction(Decimal::from_parts(percent, 0, 0, false, 2))
    }

    pub fn new(value: Decimal) -> Result<Self, CalcError> {
        if value < Decimal::ZERO || value > Decimal::ONE {
            return Err(CalcError::FractionOutOfRange(value));
        }
        Ok(Fraction(value))
    }

    pub fn from_percent(percent: Decimal) -> Result<Self, CalcError> {
        Fraction::new(percent / Decimal::ONE_HUNDRED)
    }

    pub fn value(self) -> Decimal {
        self.0
    }

    /// `1 − fraction`.
    pub fn complement(self) -> Fraction {
        Fraction(Decimal::ONE - self.0)
    }

    pub fn checked_add(self, other: Fraction) -> Result<Self, CalcError> {
        Fraction::new(self.0 + other.0)
    }

    pub fn rounded(self, decimal_places: u32) -> Fraction {
        Fraction(
            self.0
                .round_dp_with_strategy(decimal_places, RoundingStrategy::MidpointAwayFromZero),
        )
    }
}

/// A part of a part never leaves the 0 to 1 range.
impl Mul<Fraction> for Fraction {
    type Output = Fraction;
    fn mul(self, other: Fraction) -> Fraction {
        Fraction(self.0 * other.0)
    }
}

impl TryFrom<Decimal> for Fraction {
    type Error = CalcError;
    fn try_from(value: Decimal) -> Result<Self, Self::Error> {
        Fraction::new(value)
    }
}

impl From<Fraction> for Decimal {
    fn from(f: Fraction) -> Decimal {
        f.0
    }
}

/// Brazilian display format: `26,35%`.
impl fmt::Display for Fraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pct = (self.0 * Decimal::ONE_HUNDRED)
            .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
            .normalize();
        write!(f, "{}%", pct.to_string().replace('.', ","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn rounds_half_away_from_zero() {
        assert_eq!(
            Money::new(dec!(305.885)).rounded(),
            Money::new(dec!(305.89))
        );
        assert_eq!(
            Money::new(dec!(305.884)).rounded(),
            Money::new(dec!(305.88))
        );
        assert_eq!(Money::new(dec!(-0.005)).rounded(), Money::new(dec!(-0.01)));
    }

    #[test]
    fn displays_in_brazilian_reais() {
        assert_eq!(Money::new(dec!(1234567.891)).to_string(), "R$ 1.234.567,89");
        assert_eq!(Money::new(dec!(62)).to_string(), "R$ 62,00");
        assert_eq!(Money::new(dec!(-226.11)).to_string(), "-R$ 226,11");
    }

    #[test]
    fn rejects_rate_out_of_range() {
        assert!(TaxRate::new(dec!(1.01)).is_err());
        assert!(TaxRate::new(dec!(-0.01)).is_err());
        assert_eq!(
            TaxRate::from_percent(dec!(10.4)).map(TaxRate::value),
            Ok(dec!(0.104))
        );
    }

    #[test]
    fn removes_tax_charged_on_top() {
        let total = Money::new(dec!(10000));
        let rate = TaxRate::new(dec!(0.105)).expect("valid rate");
        assert_eq!(
            total.excluding_tax_on_top(rate).rounded(),
            Money::new(dec!(9049.77))
        );
    }

    #[test]
    fn serializes_as_string() {
        let json = serde_json::to_string(&Money::new(dec!(3602.10))).expect("serializes");
        assert_eq!(json, "\"3602.10\"");
        let rate: Result<TaxRate, _> = serde_json::from_str("\"1.5\"");
        assert!(rate.is_err());
    }
}
