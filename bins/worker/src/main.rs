//! Worker do your_own_cfo: consome a fila de tarefas e executa importação,
//! recálculo, geração de relatório e expurgo de XMLs.

mod tarefas;

use std::time::Duration;

use anyhow::Context;
use fila::{Fila, FilaPostgres};
use tokio::sync::watch;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

/// Tentativas antes de uma tarefa ficar com status `erro`.
const MAX_TENTATIVAS: i16 = 5;
/// Espera quando a fila está vazia.
const ESPERA_FILA_VAZIA: Duration = Duration::from_secs(2);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let url = std::env::var("DATABASE_URL").context("defina DATABASE_URL")?;
    let fila = FilaPostgres::conectar(&url, MAX_TENTATIVAS)
        .await
        .context("conectar ao Postgres")?;

    let devolvidas = fila.recuperar_presas(15).await?;
    if devolvidas > 0 {
        warn!(
            devolvidas,
            "tarefas presas em 'rodando' voltaram para a fila"
        );
    }

    let (avisar_parada, parada) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("sinal de parada recebido; termina a tarefa atual e sai");
            let _ = avisar_parada.send(true);
        }
    });

    info!(versao_motor = motor::VERSAO_MOTOR, "worker iniciado");
    rodar(&fila, parada).await;
    info!("worker encerrado");
    Ok(())
}

/// Laço principal. Nunca interrompe uma tarefa no meio: só para entre uma e outra.
async fn rodar<F: Fila>(fila: &F, mut parada: watch::Receiver<bool>) {
    while !*parada.borrow() {
        match processar_proxima(fila).await {
            Ok(true) => {}
            Ok(false) => {
                tokio::select! {
                    _ = tokio::time::sleep(ESPERA_FILA_VAZIA) => {}
                    _ = parada.changed() => {}
                }
            }
            Err(e) => {
                error!(erro = %e, "falha ao falar com a fila");
                tokio::time::sleep(ESPERA_FILA_VAZIA).await;
            }
        }
    }
}

/// Reserva e executa uma tarefa. Devolve `false` quando a fila está vazia.
async fn processar_proxima<F: Fila>(fila: &F) -> Result<bool, fila::ErroFila> {
    let Some(job) = fila.reservar().await? else {
        return Ok(false);
    };
    info!(id = job.id, tipo = %job.tipo, tentativa = job.tentativas, "tarefa reservada");
    match tarefas::executar(&job).await {
        Ok(()) => {
            fila.concluir(job.id).await?;
            info!(id = job.id, "tarefa concluída");
        }
        Err(e) => {
            warn!(id = job.id, erro = %e, "tarefa falhou");
            fila.falhar(job.id, &format!("{e:#}")).await?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod testes {
    use super::*;
    use fila::Situacao;
    use fila::{FilaMemoria, NovoJob, TipoJob};
    use serde_json::json;

    #[tokio::test]
    async fn fila_vazia_nao_processa_nada() {
        let fila = FilaMemoria::new(1);
        assert!(!processar_proxima(&fila).await.expect("fila responde"));
    }

    #[tokio::test]
    async fn tarefa_nao_implementada_termina_em_erro() {
        let fila = FilaMemoria::new(1);
        let id = fila
            .enfileirar(NovoJob {
                tipo: TipoJob::Relatorio,
                payload: json!({ "calculo_id": "c1" }),
            })
            .await
            .expect("enfileira");
        assert!(processar_proxima(&fila).await.expect("processa"));
        assert!(matches!(fila.situacao(id).await, Some(Situacao::Erro(_))));
    }

    #[tokio::test]
    async fn para_quando_recebe_o_sinal() {
        let fila = FilaMemoria::new(1);
        let (avisar, parada) = watch::channel(true);
        rodar(&fila, parada).await;
        drop(avisar);
    }
}
