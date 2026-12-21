//! RN-02: alíquota efetiva do Simples Nacional.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::erro::ErroCalculo;
use crate::regras::{Anexo, Partilha, Regras};
use crate::valores::{Aliquota, Dinheiro};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliquotaEfetiva {
    pub faixa: u8,
    pub aliquota: Aliquota,
    pub partilha: Partilha,
}

/// `AlíqEf = (RBT12 × AlíqNominal − ParcelaDeduzir) ÷ RBT12`.
///
/// Com RBT12 igual a zero (empresa sem faturamento nos 12 meses anteriores), usa a alíquota
/// nominal da 1ª faixa. A regra de proporcionalização do início de atividade fica para depois.
pub fn aliquota_efetiva(
    regras: &Regras,
    anexo: Anexo,
    rbt12: Dinheiro,
) -> Result<AliquotaEfetiva, ErroCalculo> {
    rbt12.exigir_nao_negativo("rbt12")?;
    let faixa = regras.faixa(anexo, rbt12)?;

    let aliquota = if rbt12.e_zero() {
        faixa.aliquota_nominal
    } else {
        let bruto = rbt12.valor() * faixa.aliquota_nominal.valor() - faixa.parcela_deduzir.valor();
        Aliquota::nova((bruto / rbt12.valor()).max(Decimal::ZERO))?
    };

    Ok(AliquotaEfetiva {
        faixa: faixa.numero,
        aliquota,
        partilha: faixa.partilha,
    })
}
