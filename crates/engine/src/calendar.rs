//! A calendar month as plain data. The engine never reads a clock or parses dates.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A calendar month, written as `2027-03`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct YearMonth {
    year: u16,
    month: u8,
}

impl YearMonth {
    /// `None` when the month is not in 1..=12 or the year has more than four digits.
    pub fn new(year: u16, month: u8) -> Option<Self> {
        ((1..=12).contains(&month) && year <= 9999).then_some(YearMonth { year, month })
    }

    pub fn year(self) -> u16 {
        self.year
    }

    pub fn month(self) -> u8 {
        self.month
    }

    /// The month after this one.
    pub fn next(self) -> Self {
        if self.month == 12 {
            YearMonth {
                year: self.year.saturating_add(1),
                month: 1,
            }
        } else {
            YearMonth {
                month: self.month + 1,
                ..self
            }
        }
    }
}

impl fmt::Display for YearMonth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}", self.year, self.month)
    }
}

impl From<YearMonth> for String {
    fn from(month: YearMonth) -> String {
        month.to_string()
    }
}

impl TryFrom<String> for YearMonth {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let parse = || {
            let (year, month) = text.split_once('-')?;
            if year.len() != 4 || month.len() != 2 {
                return None;
            }
            YearMonth::new(year.parse().ok()?, month.parse().ok()?)
        };
        parse().ok_or_else(|| format!("invalid month {text:?}, expected YYYY-MM"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ym(year: u16, month: u8) -> YearMonth {
        YearMonth::new(year, month).expect("valid month")
    }

    #[test]
    fn next_crosses_the_year() {
        assert_eq!(ym(2026, 11).next(), ym(2026, 12));
        assert_eq!(ym(2026, 12).next(), ym(2027, 1));
        assert!(ym(2026, 12) < ym(2027, 1));
    }

    #[test]
    fn travels_as_text_and_refuses_what_is_not_a_month() {
        let json = serde_json::to_string(&ym(2027, 3)).expect("serializes");
        assert_eq!(json, r#""2027-03""#);
        assert_eq!(
            serde_json::from_str::<YearMonth>(&json).expect("parses"),
            ym(2027, 3)
        );
        for bad in [
            "2027-13", "2027-00", "2027-3", "27-03", "2027/03", "", "abcd-ef",
        ] {
            let json = serde_json::to_string(bad).expect("serializes");
            serde_json::from_str::<YearMonth>(&json).expect_err(bad);
        }
        assert_eq!(YearMonth::new(2027, 13), None);
    }
}
