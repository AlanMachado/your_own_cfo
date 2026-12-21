//! RN-02: Simples Nacional effective rate.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::error::CalcError;
use crate::rules::{Annex, Apportionment, Rules};
use crate::values::{Money, TaxRate};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffectiveRate {
    pub bracket: u8,
    pub rate: TaxRate,
    pub apportionment: Apportionment,
}

/// `EffectiveRate = (RBT12 × NominalRate − Deduction) ÷ RBT12`.
///
/// With RBT12 equal to zero (no revenue in the previous 12 months), uses the first bracket's
/// nominal rate. The start-of-activity proportional rule comes later.
pub fn effective_rate(
    rules: &Rules,
    annex: Annex,
    rbt12: Money,
) -> Result<EffectiveRate, CalcError> {
    rbt12.ensure_non_negative("rbt12")?;
    let bracket = rules.bracket(annex, rbt12)?;

    let rate = if rbt12.is_zero() {
        bracket.nominal_rate
    } else {
        let gross = rbt12.value() * bracket.nominal_rate.value() - bracket.deduction.value();
        TaxRate::new((gross / rbt12.value()).max(Decimal::ZERO))?
    };

    Ok(EffectiveRate {
        bracket: bracket.number,
        rate,
        apportionment: bracket.apportionment,
    })
}
