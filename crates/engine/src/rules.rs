//! Legal rules as data. The engine never hard-codes a rate: everything comes from
//! [`Rules`], loaded from the database with an effective date and a legal source.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::CalcError;
use crate::values::{Fraction, Money, TaxRate};

/// Simples Nacional annex (LC 123/2006, Annexes I to V).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Annex {
    I,
    II,
    III,
    IV,
    V,
}

impl Annex {
    /// Roman numeral used in the database and in rule files.
    pub fn as_str(self) -> &'static str {
        match self {
            Annex::I => "I",
            Annex::II => "II",
            Annex::III => "III",
            Annex::IV => "IV",
            Annex::V => "V",
        }
    }

    pub fn from_code(code: &str) -> Option<Annex> {
        match code.trim() {
            "I" => Some(Annex::I),
            "II" => Some(Annex::II),
            "III" => Some(Annex::III),
            "IV" => Some(Annex::IV),
            "V" => Some(Annex::V),
            _ => None,
        }
    }
}

/// Why the law charges less CBS and IBS on a sale (LC 214/2025, Title IV). How much less is in
/// [`Rules::rate_reductions`]; which sales qualify is for the accountant to say.
///
/// Only the standard regime has them: inside the DAS the annex rate applies to every sale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateReduction {
    /// Services of regulated intellectual professions, such as law and engineering (art. 127).
    RegulatedProfessions,
    /// Education, health, medicines, food and the other items of art. 128.
    EssentialItems,
    /// The national basic food basket and the other items of arts. 125 and 143.
    ZeroRated,
}

impl RateReduction {
    pub const ALL: [RateReduction; 3] = [
        RateReduction::RegulatedProfessions,
        RateReduction::EssentialItems,
        RateReduction::ZeroRated,
    ];

    /// Code used in the database, in rule files and in settings.
    pub fn as_str(self) -> &'static str {
        match self {
            RateReduction::RegulatedProfessions => "regulated_professions",
            RateReduction::EssentialItems => "essential_items",
            RateReduction::ZeroRated => "zero_rated",
        }
    }

    pub fn from_code(code: &str) -> Option<RateReduction> {
        Self::ALL.into_iter().find(|r| r.as_str() == code)
    }
}

/// Shares of the DAS ("partilha") that Phase 1 uses. The others (IRPJ, CSLL, CPP, IPI) are not
/// used by any calculation and are left out of the model for now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Apportionment {
    pub cbs: Fraction,
    pub ibs: Fraction,
    /// ICMS (Annexes I and II) or ISS (III to V). `None` when the rule set does not have it;
    /// only needed by [`HybridBase::ExcludingIcmsIss`](crate::settings::HybridBase).
    #[serde(default)]
    pub icms_iss: Option<Fraction>,
}

/// CBS and IBS rates of the standard regime on a date.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CbsIbsRates {
    pub cbs: TaxRate,
    pub ibs: TaxRate,
}

impl Apportionment {
    /// Sum of the CBS and IBS shares (`p_CBS + p_IBS`).
    pub fn cbs_ibs(&self) -> Result<Fraction, CalcError> {
        self.cbs.checked_add(self.ibs)
    }
}

/// Limit of the ISS inside the DAS. Above an effective rate, the ISS stops at `iss_rate` and the
/// other taxes share what is left of the effective rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssCap {
    /// The cap applies when the effective rate is higher than this.
    pub above: TaxRate,
    /// The ISS due under the cap, over the revenue.
    pub iss_rate: TaxRate,
    /// Shares of `effective rate − iss_rate`, not of the whole DAS.
    pub cbs: Fraction,
    pub ibs: Fraction,
}

impl IssCap {
    /// The same split expressed as shares of the whole DAS.
    pub fn apportionment(&self, effective_rate: TaxRate) -> Result<Apportionment, CalcError> {
        let iss = Fraction::new(self.iss_rate.value() / effective_rate.value())?;
        Ok(Apportionment {
            cbs: self.cbs * iss.complement(),
            ibs: self.ibs * iss.complement(),
            icms_iss: Some(iss),
        })
    }
}

/// One revenue bracket ("faixa") of a Simples Nacional annex.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimplesBracket {
    pub annex: Annex,
    /// 1 to 6.
    pub number: u8,
    /// Upper RBT12 limit of the bracket, inclusive.
    pub rbt12_limit: Money,
    pub nominal_rate: TaxRate,
    /// "Parcela a deduzir".
    pub deduction: Money,
    pub apportionment: Apportionment,
    #[serde(default)]
    pub iss_cap: Option<IssCap>,
}

/// Rule set in force on a date.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// E.g. `"2027.1"`. Stored with every calculation (RN-13).
    pub version: String,
    /// Start of validity, ISO 8601 (`"2027-01-01"`).
    pub effective_from: String,
    pub cbs_rate: TaxRate,
    pub ibs_rate: TaxRate,
    /// "Sublimite": above this revenue, ICMS, ISS and IBS are paid outside the DAS. The engine
    /// does not calculate that situation, so it refuses an RBT12 above it.
    #[serde(default)]
    pub revenue_sublimit: Option<Money>,
    /// Part of the CBS and IBS rates that each reduction takes away (`0.6` = 60% less).
    #[serde(default)]
    pub rate_reductions: BTreeMap<RateReduction, Fraction>,
    pub brackets: Vec<SimplesBracket>,
}

impl Rules {
    pub fn cbs_ibs_rates(&self) -> CbsIbsRates {
        CbsIbsRates {
            cbs: self.cbs_rate,
            ibs: self.ibs_rate,
        }
    }

    /// `t_CBS + t_IBS`.
    pub fn total_rate(&self) -> Result<TaxRate, CalcError> {
        self.cbs_rate.checked_add(self.ibs_rate)
    }

    /// `t_CBS + t_IBS` after a reduction.
    pub fn reduced_rate(&self, reduction: RateReduction) -> Result<TaxRate, CalcError> {
        let taken = self
            .rate_reductions
            .get(&reduction)
            .ok_or(CalcError::MissingRateReduction { reduction })?;
        Ok(self.total_rate()? * taken.complement())
    }

    /// The annex bracket that the RBT12 falls into: the first whose limit is at least the RBT12.
    pub fn bracket(&self, annex: Annex, rbt12: Money) -> Result<&SimplesBracket, CalcError> {
        let mut in_annex: Vec<&SimplesBracket> =
            self.brackets.iter().filter(|b| b.annex == annex).collect();
        if in_annex.is_empty() {
            return Err(CalcError::MissingRule { annex });
        }
        in_annex.sort_by_key(|b| b.number);
        in_annex
            .into_iter()
            .find(|b| rbt12 <= b.rbt12_limit)
            .ok_or(CalcError::Rbt12AboveBrackets(rbt12))
    }

    /// Refuses brackets that cannot be a real annex, to catch typing mistakes in rule files:
    /// numbers out of sequence, limits out of order, shares above 100%, a misplaced ISS cap.
    pub fn check(&self) -> Result<(), CalcError> {
        for annex in [Annex::I, Annex::II, Annex::III, Annex::IV, Annex::V] {
            let mut in_annex: Vec<&SimplesBracket> =
                self.brackets.iter().filter(|b| b.annex == annex).collect();
            in_annex.sort_by_key(|b| b.number);
            let mut previous_limit = Money::ZERO;
            for (expected, b) in (1u8..).zip(in_annex) {
                let invalid = |reason| CalcError::InvalidRules {
                    annex,
                    bracket: b.number,
                    reason,
                };
                if b.number != expected {
                    return Err(invalid("brackets must be numbered from 1, without gaps"));
                }
                if b.rbt12_limit <= previous_limit {
                    return Err(invalid("RBT12 limits must increase"));
                }
                previous_limit = b.rbt12_limit;
                let a = &b.apportionment;
                a.cbs_ibs()
                    .and_then(|p| p.checked_add(a.icms_iss.unwrap_or(Fraction::ZERO)))
                    .map_err(|_| invalid("shares of the DAS add up to more than 100%"))?;
                if let Some(cap) = &b.iss_cap {
                    if matches!(annex, Annex::I | Annex::II) {
                        return Err(invalid("annexes I and II have no ISS"));
                    }
                    if cap.above < cap.iss_rate {
                        return Err(invalid("the ISS cap starts below the ISS it allows"));
                    }
                    cap.cbs
                        .checked_add(cap.ibs)
                        .map_err(|_| invalid("shares under the ISS cap exceed 100%"))?;
                }
            }
        }
        Ok(())
    }
}
