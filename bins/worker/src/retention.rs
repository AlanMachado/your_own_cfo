//! Legal retention of fiscal XMLs.

use chrono::{Datelike, NaiveDate};

/// Years the XML must be kept, counted from the first day of the year after issue (CTN art. 173).
pub const RETENTION_YEARS: i32 = 5;

/// Last day the XML must be kept: December 31 of the fifth year after the issue year.
/// An invoice issued in 2027 is kept until 2032-12-31.
pub fn keep_until(issued_on: NaiveDate) -> NaiveDate {
    let year = issued_on.year() + RETENTION_YEARS;
    NaiveDate::from_ymd_opt(year, 12, 31).unwrap_or(NaiveDate::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
    }

    #[test]
    fn keeps_until_end_of_fifth_following_year() {
        assert_eq!(keep_until(date(2027, 1, 15)), date(2032, 12, 31));
        assert_eq!(keep_until(date(2027, 12, 31)), date(2032, 12, 31));
        assert_eq!(keep_until(date(2028, 1, 1)), date(2033, 12, 31));
    }
}
