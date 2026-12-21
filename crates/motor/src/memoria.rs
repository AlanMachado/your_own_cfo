//! Memória de cálculo: cada passo com a regra aplicada, a fórmula com os números e o resultado.
//! É o que a tela de detalhe e o relatório mostram ao contador.

use serde::{Deserialize, Serialize};

use crate::valores::Dinheiro;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassoCalculo {
    /// Ex.: `"RN-07"`.
    pub regra: String,
    pub descricao: String,
    /// Ex.: `"R$ 9.938,00 × 4% × (1 − 15,5%)"`.
    pub formula: String,
    pub valor: Dinheiro,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memoria(Vec<PassoCalculo>);

impl Memoria {
    pub fn registrar(
        &mut self,
        regra: &str,
        descricao: &str,
        formula: String,
        valor: Dinheiro,
    ) -> Dinheiro {
        self.0.push(PassoCalculo {
            regra: regra.to_owned(),
            descricao: descricao.to_owned(),
            formula,
            valor,
        });
        valor
    }

    pub fn passos(self) -> Vec<PassoCalculo> {
        self.0
    }
}
