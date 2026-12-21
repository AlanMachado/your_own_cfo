use rust_decimal::Decimal;
use thiserror::Error;

use crate::regras::Anexo;
use crate::valores::Dinheiro;

/// Erros de cálculo. Cada variante tem um código estável que a API devolve ao cliente.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErroCalculo {
    #[error("alíquota fora do intervalo de 0 a 1: {0}")]
    AliquotaForaDoIntervalo(Decimal),

    #[error("fração fora do intervalo de 0 a 1: {0}")]
    FracaoForaDoIntervalo(Decimal),

    #[error("nenhuma regra cadastrada para o anexo {anexo:?}")]
    RegraAusente { anexo: Anexo },

    #[error("RBT12 de {0} está acima da última faixa do anexo")]
    Rbt12ForaDasFaixas(Dinheiro),

    #[error("o campo {campo} não pode ser negativo")]
    ValorNegativo { campo: &'static str },

    #[error("não há vendas no período")]
    VendasZeradas,
}

impl ErroCalculo {
    /// Código estável, usado na resposta 422 da API.
    pub fn codigo(&self) -> &'static str {
        match self {
            ErroCalculo::AliquotaForaDoIntervalo(_) => "ALIQUOTA_FORA_DO_INTERVALO",
            ErroCalculo::FracaoForaDoIntervalo(_) => "FRACAO_FORA_DO_INTERVALO",
            ErroCalculo::RegraAusente { .. } => "REGRA_AUSENTE",
            ErroCalculo::Rbt12ForaDasFaixas(_) => "RBT12_FORA_DAS_FAIXAS",
            ErroCalculo::ValorNegativo { .. } => "VALOR_NEGATIVO",
            ErroCalculo::VendasZeradas => "VENDAS_ZERADAS",
        }
    }
}
