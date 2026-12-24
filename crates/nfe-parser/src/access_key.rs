//! Access key ("chave de acesso"): 44 digits on NF-e and NFC-e, 50 characters on the NFS-e.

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

/// Validates the format of an NFS-e key. Accepts the `Id` attribute with its `NFS` prefix.
///
/// Keys issued since layout 1.02 may have letters, in the CNPJ and in the final code. The check
/// digit is not verified: the documentation at hand does not say how letters enter it.
pub fn validate_nfse(raw: &str) -> Result<String, ParseError> {
    let key = raw.trim().trim_start_matches("NFS");
    let valid = key.len() == 50
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        // City code (7), generating environment (1) and kind of taxpayer id (1).
        && key.bytes().take(9).all(|b| b.is_ascii_digit());
    if valid {
        Ok(key.to_owned())
    } else {
        Err(ParseError::InvalidAccessKey(raw.to_owned()))
    }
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
    fn accepts_nfse_keys_with_letters() {
        let digits = "23044002223456789000100000000000000127030000000017";
        let letters = "23044002212ABC34501DE350000000000127030000100A1Z07";
        for key in [digits, letters] {
            assert_eq!(key.len(), 50);
            assert_eq!(validate_nfse(&format!("NFS{key}")), Ok(key.to_owned()));
        }
        assert!(validate_nfse(&digits[1..]).is_err());
        assert!(validate_nfse(&letters.to_lowercase()).is_err());
        assert!(validate_nfse(&digits.replacen('2', "X", 1)).is_err());
    }

    #[test]
    fn rejects_wrong_digit_and_wrong_format() {
        assert!(validate("23270112345678000199550010000000011000000011").is_err());
        assert!(validate("123").is_err());
        assert!(validate("2327011234567800019955001000000001100000001X").is_err());
    }
}
