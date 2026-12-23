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
    /// The ISS reached its cap, so the apportionment is not the bracket's usual one.
    pub iss_capped: bool,
}

/// `EffectiveRate = (RBT12 × NominalRate − Deduction) ÷ RBT12`.
///
/// With RBT12 equal to zero (no revenue in the previous 12 months), uses the first bracket's
/// nominal rate. The start-of-activity proportional rule comes later. Above the revenue sublimit
/// the calculation is refused, because ICMS, ISS and IBS leave the DAS.
pub fn effective_rate(
    rules: &Rules,
    annex: Annex,
    rbt12: Money,
) -> Result<EffectiveRate, CalcError> {
    rbt12.ensure_non_negative("rbt12")?;
    if let Some(sublimit) = rules.revenue_sublimit.filter(|limit| rbt12 > *limit) {
        return Err(CalcError::Rbt12AboveSublimit { rbt12, sublimit });
    }
    let bracket = rules.bracket(annex, rbt12)?;

    let rate = if rbt12.is_zero() {
        bracket.nominal_rate
    } else {
        let gross = rbt12.value() * bracket.nominal_rate.value() - bracket.deduction.value();
        TaxRate::new((gross / rbt12.value()).max(Decimal::ZERO))?
    };

    let cap = bracket.iss_cap.filter(|cap| rate > cap.above);
    Ok(EffectiveRate {
        bracket: bracket.number,
        rate,
        apportionment: match cap {
            Some(cap) => cap.apportionment(rate)?,
            None => bracket.apportionment,
        },
        iss_capped: cap.is_some(),
    })
}
