//! Legal rules as data. The engine never hard-codes a rate: everything comes from
//! [`Rules`], loaded from the database with an effective date and a legal source.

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
}
