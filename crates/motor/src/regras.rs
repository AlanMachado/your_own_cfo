//! Regras legais como dados. O motor nunca tem uma alíquota escrita no código:
//! tudo vem de [`Regras`], carregadas do banco com vigência e fonte legal.

use serde::{Deserialize, Serialize};

use crate::erro::ErroCalculo;
use crate::valores::{Aliquota, Dinheiro, Fracao};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Anexo {
    I,
    II,
    III,
    IV,
    V,
}

/// Fatias de CBS e IBS dentro do DAS. As demais fatias (IRPJ, CSLL, CPP, ICMS, ISS)
/// não entram em nenhum cálculo da Fase 1 e ficam fora do modelo por enquanto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partilha {
    pub cbs: Fracao,
    pub ibs: Fracao,
}

impl Partilha {
    /// Soma das fatias de CBS e IBS (`p_CBS + p_IBS`).
    pub fn cbs_ibs(&self) -> Result<Fracao, ErroCalculo> {
        self.cbs.somar(self.ibs)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FaixaSimples {
    pub anexo: Anexo,
    /// 1 a 6.
    pub numero: u8,
    /// Limite superior de RBT12 da faixa, inclusive.
    pub limite_rbt12: Dinheiro,
    pub aliquota_nominal: Aliquota,
    pub parcela_deduzir: Dinheiro,
    pub partilha: Partilha,
}

/// Conjunto de regras vigente numa data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Regras {
    /// Ex.: `"2027.1"`. Gravada junto com cada cálculo (RN-13).
    pub versao: String,
    /// Data de início de vigência, ISO 8601 (`"2027-01-01"`).
    pub vigencia: String,
    pub t_cbs: Aliquota,
    pub t_ibs: Aliquota,
    pub faixas: Vec<FaixaSimples>,
}

impl Regras {
    /// `t_CBS + t_IBS`.
    pub fn t_total(&self) -> Result<Aliquota, ErroCalculo> {
        self.t_cbs.somar(self.t_ibs)
    }

    /// A faixa do anexo em que o RBT12 se encaixa: a primeira cujo limite é maior ou igual ao RBT12.
    pub fn faixa(&self, anexo: Anexo, rbt12: Dinheiro) -> Result<&FaixaSimples, ErroCalculo> {
        let mut do_anexo: Vec<&FaixaSimples> =
            self.faixas.iter().filter(|f| f.anexo == anexo).collect();
        if do_anexo.is_empty() {
            return Err(ErroCalculo::RegraAusente { anexo });
        }
        do_anexo.sort_by_key(|f| f.numero);
        do_anexo
            .into_iter()
            .find(|f| rbt12 <= f.limite_rbt12)
            .ok_or(ErroCalculo::Rbt12ForaDasFaixas(rbt12))
    }
}
