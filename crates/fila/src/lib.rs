//! Fila de tarefas do worker, guardada na tabela `job` do próprio Postgres.
//!
//! Vários workers podem consumir a mesma fila: cada um reserva uma tarefa com
//! `FOR UPDATE SKIP LOCKED`, então nenhuma tarefa é pega duas vezes.

mod memoria;
mod postgres;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use memoria::{FilaMemoria, Situacao};
pub use postgres::FilaPostgres;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TipoJob {
    /// Ler um ZIP de XMLs e gravar as notas.
    Importacao,
    /// Recalcular comparador e caixa de uma empresa.
    Recalculo,
    /// Gerar o PDF de um cálculo.
    Relatorio,
    /// Apagar XMLs cujo prazo legal de guarda terminou.
    Expurgo,
}

impl TipoJob {
    pub fn como_texto(self) -> &'static str {
        match self {
            TipoJob::Importacao => "importacao",
            TipoJob::Recalculo => "recalculo",
            TipoJob::Relatorio => "relatorio",
            TipoJob::Expurgo => "expurgo",
        }
    }
}

impl fmt::Display for TipoJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.como_texto())
    }
}

impl FromStr for TipoJob {
    type Err = ErroFila;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "importacao" => Ok(TipoJob::Importacao),
            "recalculo" => Ok(TipoJob::Recalculo),
            "relatorio" => Ok(TipoJob::Relatorio),
            "expurgo" => Ok(TipoJob::Expurgo),
            outro => Err(ErroFila::TipoDesconhecido(outro.to_owned())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NovoJob {
    pub tipo: TipoJob,
    pub payload: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub id: i64,
    pub tipo: TipoJob,
    pub payload: serde_json::Value,
    /// Quantas vezes a tarefa já foi reservada, contando a atual.
    pub tentativas: i16,
}

#[derive(Debug, Error)]
pub enum ErroFila {
    #[error("tipo de job desconhecido: {0}")]
    TipoDesconhecido(String),

    #[error("erro no banco: {0}")]
    Banco(#[from] sqlx::Error),
}

/// Operações da fila. Implementada para Postgres (produção) e memória (testes).
#[allow(async_fn_in_trait)]
pub trait Fila {
    async fn enfileirar(&self, job: NovoJob) -> Result<i64, ErroFila>;

    /// Reserva a próxima tarefa pronta para rodar, se houver.
    async fn reservar(&self) -> Result<Option<Job>, ErroFila>;

    async fn concluir(&self, id: i64) -> Result<(), ErroFila>;

    /// Registra a falha. Volta para a fila com espera crescente até o limite de tentativas;
    /// depois disso fica com status `erro`.
    async fn falhar(&self, id: i64, erro: &str) -> Result<(), ErroFila>;
}

/// Espera antes de tentar de novo: 30 s × número de tentativas.
pub fn espera_em_segundos(tentativas: i16) -> i64 {
    30 * i64::from(tentativas.max(1))
}
