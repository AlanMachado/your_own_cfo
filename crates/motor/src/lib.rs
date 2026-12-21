//! Motor de cálculo do your_own_cfo.
//!
//! Biblioteca pura: não acessa banco, rede, disco nem relógio. Recebe as regras legais
//! e as entradas como dados e devolve o resultado com a memória de cálculo.
//! As regras de negócio citadas (RN-xx) estão no documento de requisitos da Fase 1.

pub mod comparador;
pub mod erro;
pub mod memoria;
pub mod regras;
pub mod simples;
pub mod valores;

pub use comparador::{
    Cenario, Comparacao, Confianca, EntradaComparador, Regime, ResultadoRegime, comparar,
};
pub use erro::ErroCalculo;
pub use memoria::PassoCalculo;
pub use regras::{Anexo, FaixaSimples, Partilha, Regras};
pub use simples::{AliquotaEfetiva, aliquota_efetiva};
pub use valores::{Aliquota, Dinheiro, Fracao};

/// Versão do motor, gravada junto com cada cálculo (RN-13).
pub const VERSAO_MOTOR: &str = env!("CARGO_PKG_VERSION");
