//! Calculation trace ("memória de cálculo"): each step with the rule applied, the formula
//! with its numbers and the result. It is what the detail screen shows; the report has the summary.
//!
//! `description` and `formula` are user-facing text for Brazilian accountants,
//! so they stay in Portuguese and use the Brazilian number format.

use serde::{Deserialize, Serialize};

use crate::values::Money;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcStep {
    /// E.g. `"RN-07"`.
    pub rule: String,
    pub description: String,
    /// E.g. `"R$ 9.938,00 × 4% × (1 − 15,5%)"`.
    pub formula: String,
    pub value: Money,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace(Vec<CalcStep>);

impl Trace {
    /// Records a step and returns its value, so the calculation and its explanation stay together.
    pub fn record(
        &mut self,
        rule: &str,
        description: &str,
        formula: String,
        value: Money,
    ) -> Money {
        self.0.push(CalcStep {
            rule: rule.to_owned(),
            description: description.to_owned(),
            formula,
            value,
        });
        value
    }

    pub fn into_steps(self) -> Vec<CalcStep> {
        self.0
    }
}
