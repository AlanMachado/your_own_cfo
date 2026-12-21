//! Tipos de valor do motor. Nenhum deles usa ponto flutuante.
//!
//! As operações permitidas são só as que fazem sentido tributário:
//! `Dinheiro × Aliquota`, `Dinheiro × Fracao`, `Dinheiro ± Dinheiro`.
//! `Dinheiro × Dinheiro` não existe e não compila.

use std::fmt;
use std::iter::Sum;
use std::ops::{Add, Mul, Neg, Sub};

use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

use crate::erro::ErroCalculo;

/// Valor em reais. Guarda a precisão completa; arredonda só quando [`Dinheiro::arredondar`] é chamado (RN-01).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Dinheiro(Decimal);

impl Dinheiro {
    pub const ZERO: Dinheiro = Dinheiro(Decimal::ZERO);

    pub fn new(valor: Decimal) -> Self {
        Dinheiro(valor)
    }

    pub fn valor(self) -> Decimal {
        self.0
    }

    /// Duas casas decimais, metade para cima (RN-01).
    pub fn arredondar(self) -> Self {
        Dinheiro(
            self.0
                .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero),
        )
    }

    pub fn e_negativo(self) -> bool {
        self.0 < Decimal::ZERO
    }

    pub fn e_zero(self) -> bool {
        self.0.is_zero()
    }

    /// Retira de um valor que já contém o tributo calculado por fora: `valor ÷ (1 + alíquota)`.
    pub fn sem_tributo_por_fora(self, aliquota: Aliquota) -> Self {
        Dinheiro(self.0 / (Decimal::ONE + aliquota.valor()))
    }

    /// Quanto este valor representa de `total`. `None` quando o total é zero.
    pub fn fracao_de(self, total: Dinheiro) -> Option<Fracao> {
        if total.0.is_zero() {
            return None;
        }
        Fracao::nova(self.0 / total.0).ok()
    }

    /// Erro se o valor for negativo; usado para validar entradas.
    pub fn exigir_nao_negativo(self, campo: &'static str) -> Result<Self, ErroCalculo> {
        if self.e_negativo() {
            Err(ErroCalculo::ValorNegativo { campo })
        } else {
            Ok(self)
        }
    }
}

impl Add for Dinheiro {
    type Output = Dinheiro;
    fn add(self, outro: Dinheiro) -> Dinheiro {
        Dinheiro(self.0 + outro.0)
    }
}

impl Sub for Dinheiro {
    type Output = Dinheiro;
    fn sub(self, outro: Dinheiro) -> Dinheiro {
        Dinheiro(self.0 - outro.0)
    }
}

impl Neg for Dinheiro {
    type Output = Dinheiro;
    fn neg(self) -> Dinheiro {
        Dinheiro(-self.0)
    }
}

impl Mul<Aliquota> for Dinheiro {
    type Output = Dinheiro;
    fn mul(self, aliquota: Aliquota) -> Dinheiro {
        Dinheiro(self.0 * aliquota.0)
    }
}

impl Mul<Fracao> for Dinheiro {
    type Output = Dinheiro;
    fn mul(self, fracao: Fracao) -> Dinheiro {
        Dinheiro(self.0 * fracao.0)
    }
}

impl Sum for Dinheiro {
    fn sum<I: Iterator<Item = Dinheiro>>(iter: I) -> Dinheiro {
        iter.fold(Dinheiro::ZERO, |a, b| a + b)
    }
}

/// Formato brasileiro: `R$ 1.234,56`.
impl fmt::Display for Dinheiro {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let arredondado = self.arredondar().0;
        let negativo = arredondado < Decimal::ZERO;
        let texto = format!("{:.2}", arredondado.abs());
        let (inteiro, centavos) = texto.split_once('.').unwrap_or((texto.as_str(), "00"));
        let mut com_milhar = String::new();
        for (i, c) in inteiro.chars().enumerate() {
            if i > 0 && (inteiro.len() - i) % 3 == 0 {
                com_milhar.push('.');
            }
            com_milhar.push(c);
        }
        let sinal = if negativo { "-" } else { "" };
        write!(f, "{sinal}R$ {com_milhar},{centavos}")
    }
}

/// Alíquota de tributo, entre 0 e 1 (`0.104` = 10,4%).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "Decimal", into = "Decimal")]
pub struct Aliquota(Decimal);

impl Aliquota {
    pub fn nova(valor: Decimal) -> Result<Self, ErroCalculo> {
        if valor < Decimal::ZERO || valor > Decimal::ONE {
            return Err(ErroCalculo::AliquotaForaDoIntervalo(valor));
        }
        Ok(Aliquota(valor))
    }

    /// A partir de um percentual: `de_percentual(dec!(10.4))` = 10,4%.
    pub fn de_percentual(percentual: Decimal) -> Result<Self, ErroCalculo> {
        Aliquota::nova(percentual / Decimal::ONE_HUNDRED)
    }

    pub fn valor(self) -> Decimal {
        self.0
    }

    pub fn somar(self, outra: Aliquota) -> Result<Self, ErroCalculo> {
        Aliquota::nova(self.0 + outra.0)
    }
}

impl TryFrom<Decimal> for Aliquota {
    type Error = ErroCalculo;
    fn try_from(valor: Decimal) -> Result<Self, Self::Error> {
        Aliquota::nova(valor)
    }
}

impl From<Aliquota> for Decimal {
    fn from(a: Aliquota) -> Decimal {
        a.0
    }
}

/// Uma alíquota aplicada a uma fração continua sendo alíquota (ex.: alíquota efetiva × fatia da partilha).
impl Mul<Fracao> for Aliquota {
    type Output = Aliquota;
    fn mul(self, fracao: Fracao) -> Aliquota {
        Aliquota(self.0 * fracao.0)
    }
}

impl fmt::Display for Aliquota {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pct = (self.0 * Decimal::ONE_HUNDRED).normalize();
        write!(f, "{}%", pct.to_string().replace('.', ","))
    }
}

/// Parte de um todo, entre 0 e 1: fatia da partilha, participação das vendas B2B, ponto de equilíbrio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "Decimal", into = "Decimal")]
pub struct Fracao(Decimal);

impl Fracao {
    pub const ZERO: Fracao = Fracao(Decimal::ZERO);
    pub const UM: Fracao = Fracao(Decimal::ONE);

    pub fn nova(valor: Decimal) -> Result<Self, ErroCalculo> {
        if valor < Decimal::ZERO || valor > Decimal::ONE {
            return Err(ErroCalculo::FracaoForaDoIntervalo(valor));
        }
        Ok(Fracao(valor))
    }

    pub fn de_percentual(percentual: Decimal) -> Result<Self, ErroCalculo> {
        Fracao::nova(percentual / Decimal::ONE_HUNDRED)
    }

    pub fn valor(self) -> Decimal {
        self.0
    }

    /// `1 − fração`.
    pub fn complemento(self) -> Fracao {
        Fracao(Decimal::ONE - self.0)
    }

    pub fn somar(self, outra: Fracao) -> Result<Self, ErroCalculo> {
        Fracao::nova(self.0 + outra.0)
    }

    pub fn arredondar(self, casas: u32) -> Fracao {
        Fracao(
            self.0
                .round_dp_with_strategy(casas, RoundingStrategy::MidpointAwayFromZero),
        )
    }
}

impl TryFrom<Decimal> for Fracao {
    type Error = ErroCalculo;
    fn try_from(valor: Decimal) -> Result<Self, Self::Error> {
        Fracao::nova(valor)
    }
}

impl From<Fracao> for Decimal {
    fn from(f: Fracao) -> Decimal {
        f.0
    }
}

impl fmt::Display for Fracao {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pct = (self.0 * Decimal::ONE_HUNDRED)
            .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
            .normalize();
        write!(f, "{}%", pct.to_string().replace('.', ","))
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn arredonda_metade_para_cima() {
        assert_eq!(
            Dinheiro::new(dec!(305.885)).arredondar(),
            Dinheiro::new(dec!(305.89))
        );
        assert_eq!(
            Dinheiro::new(dec!(305.884)).arredondar(),
            Dinheiro::new(dec!(305.88))
        );
        assert_eq!(
            Dinheiro::new(dec!(-0.005)).arredondar(),
            Dinheiro::new(dec!(-0.01))
        );
    }

    #[test]
    fn formata_em_reais() {
        assert_eq!(
            Dinheiro::new(dec!(1234567.891)).to_string(),
            "R$ 1.234.567,89"
        );
        assert_eq!(Dinheiro::new(dec!(62)).to_string(), "R$ 62,00");
        assert_eq!(Dinheiro::new(dec!(-226.11)).to_string(), "-R$ 226,11");
    }

    #[test]
    fn aliquota_fora_do_intervalo_e_recusada() {
        assert!(Aliquota::nova(dec!(1.01)).is_err());
        assert!(Aliquota::nova(dec!(-0.01)).is_err());
        assert_eq!(
            Aliquota::de_percentual(dec!(10.4)).map(Aliquota::valor),
            Ok(dec!(0.104))
        );
    }

    #[test]
    fn tira_tributo_por_fora() {
        let total = Dinheiro::new(dec!(10000));
        let t = Aliquota::nova(dec!(0.105)).expect("alíquota válida");
        assert_eq!(
            total.sem_tributo_por_fora(t).arredondar(),
            Dinheiro::new(dec!(9049.77))
        );
    }

    #[test]
    fn serializa_como_texto() {
        let json = serde_json::to_string(&Dinheiro::new(dec!(3602.10))).expect("serializa");
        assert_eq!(json, "\"3602.10\"");
        let a: Result<Aliquota, _> = serde_json::from_str("\"1.5\"");
        assert!(a.is_err());
    }
}
