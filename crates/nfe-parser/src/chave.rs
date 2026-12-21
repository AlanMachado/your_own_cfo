//! Chave de acesso de 44 dígitos da NF-e e da NFC-e.

use crate::erro::ErroParser;

/// Dígito verificador (módulo 11, pesos 2 a 9 da direita para a esquerda) dos 43 primeiros dígitos.
pub fn digito_verificador(sem_dv: &str) -> Option<u8> {
    if sem_dv.len() != 43 || !sem_dv.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let soma: u32 = sem_dv
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * (2 + (i as u32 % 8)))
        .sum();
    let resto = soma % 11;
    Some(if resto < 2 { 0 } else { (11 - resto) as u8 })
}

/// Valida formato e dígito verificador. Aceita o atributo `Id` com o prefixo `NFe`.
pub fn validar(bruta: &str) -> Result<String, ErroParser> {
    let chave = bruta.trim().trim_start_matches("NFe");
    let invalida = || ErroParser::ChaveInvalida(bruta.to_owned());
    if chave.len() != 44 || !chave.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalida());
    }
    let (corpo, dv) = chave.split_at(43);
    let esperado = digito_verificador(corpo).ok_or_else(invalida)?;
    if dv != esperado.to_string() {
        return Err(invalida());
    }
    Ok(chave.to_owned())
}

/// Modelo do documento (posições 21 e 22 da chave): `55` NF-e, `65` NFC-e.
pub fn modelo(chave: &str) -> Option<&str> {
    chave.get(20..22)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn aceita_chave_valida_com_ou_sem_prefixo() {
        let chave = "23270112345678000199550010000000011000000010";
        assert_eq!(validar(chave), Ok(chave.to_owned()));
        assert_eq!(validar(&format!("NFe{chave}")), Ok(chave.to_owned()));
        assert_eq!(modelo(chave), Some("55"));
    }

    #[test]
    fn recusa_digito_errado_e_formato_errado() {
        assert!(validar("23270112345678000199550010000000011000000011").is_err());
        assert!(validar("123").is_err());
        assert!(validar("2327011234567800019955001000000001100000001X").is_err());
    }
}
