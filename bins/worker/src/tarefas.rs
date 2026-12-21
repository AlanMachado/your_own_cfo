//! Execução de cada tipo de tarefa. Na estrutura inicial, todas ainda devolvem
//! "não implementada" e a tarefa termina com status `erro` depois das tentativas.
//! Cada uma ganha implementação na sua própria feature branch.

use anyhow::bail;
use fila::{Job, TipoJob};

pub async fn executar(job: &Job) -> anyhow::Result<()> {
    match job.tipo {
        TipoJob::Importacao => importacao(job).await,
        TipoJob::Recalculo => recalculo(job).await,
        TipoJob::Relatorio => relatorio(job).await,
        TipoJob::Expurgo => expurgo(job).await,
    }
}

/// Lê o ZIP do storage, passa cada XML pelo `nfe_parser`, grava notas e duplicatas
/// e enfileira um recálculo (fluxo "Importação de XMLs" da análise técnica).
async fn importacao(_job: &Job) -> anyhow::Result<()> {
    bail!("importação ainda não implementada")
}

/// Agrega as notas da empresa, chama `motor::comparar` e grava o cálculo.
async fn recalculo(_job: &Job) -> anyhow::Result<()> {
    bail!("recálculo ainda não implementado")
}

/// Gera o PDF de um cálculo gravado.
async fn relatorio(_job: &Job) -> anyhow::Result<()> {
    bail!("relatório ainda não implementado")
}

/// Apaga XMLs cujo `guardar_ate` passou, respeitando prorrogações.
async fn expurgo(_job: &Job) -> anyhow::Result<()> {
    bail!("expurgo ainda não implementado")
}
