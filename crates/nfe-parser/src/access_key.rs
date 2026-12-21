//! 44-digit access key ("chave de acesso") of NF-e and NFC-e.

use crate::error::ParseError;

/// Check digit (modulo 11, weights 2 to 9 from right to left) of the first 43 digits.
pub fn check_digit(without_digit: &str) -> Option<u8> {
    if without_digit.len() != 43 || !without_digit.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sum: u32 = without_digit
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * (2 + (i as u32 % 8)))
        .sum();
    let remainder = sum % 11;
    Some(if remainder < 2 {
        0
    } else {
        (11 - remainder) as u8
    })
}

/// Validates format and check digit. Accepts the `Id` attribute with its `NFe` prefix.
pub fn validate(raw: &str) -> Result<String, ParseError> {
    let key = raw.trim().trim_start_matches("NFe");
    let invalid = || ParseError::InvalidAccessKey(raw.to_owned());
    if key.len() != 44 || !key.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let (body, digit) = key.split_at(43);
    let expected = check_digit(body).ok_or_else(invalid)?;
    if digit != expected.to_string() {
        return Err(invalid());
    }
    Ok(key.to_owned())
}

/// Document model (key positions 21 and 22): `55` NF-e, `65` NFC-e.
pub fn model(key: &str) -> Option<&str> {
    key.get(20..22)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_key_with_or_without_prefix() {
        let key = "23270112345678000199550010000000011000000010";
        assert_eq!(validate(key), Ok(key.to_owned()));
        assert_eq!(validate(&format!("NFe{key}")), Ok(key.to_owned()));
        assert_eq!(model(key), Some("55"));
    }

    #[test]
    fn rejects_wrong_digit_and_wrong_format() {
        assert!(validate("23270112345678000199550010000000011000000011").is_err());
        assert!(validate("123").is_err());
        assert!(validate("2327011234567800019955001000000001100000001X").is_err());
    }
}
