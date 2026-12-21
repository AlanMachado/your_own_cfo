use std::collections::BTreeMap;

use tokio::sync::Mutex;

use crate::{ErroFila, Fila, Job, NovoJob};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Situacao {
    NaFila,
    Rodando,
    Ok,
    Erro(String),
}

#[derive(Debug)]
struct Registro {
    job: Job,
    situacao: Situacao,
}

/// Fila em memória para testes. Mesma semântica da Postgres, sem a espera entre tentativas.
#[derive(Debug)]
pub struct FilaMemoria {
    max_tentativas: i16,
    jobs: Mutex<BTreeMap<i64, Registro>>,
}

impl FilaMemoria {
    pub fn new(max_tentativas: i16) -> Self {
        FilaMemoria {
            max_tentativas,
            jobs: Mutex::new(BTreeMap::new()),
        }
    }

    pub async fn situacao(&self, id: i64) -> Option<Situacao> {
        self.jobs.lock().await.get(&id).map(|r| r.situacao.clone())
    }
}

impl Fila for FilaMemoria {
    async fn enfileirar(&self, novo: NovoJob) -> Result<i64, ErroFila> {
        let mut jobs = self.jobs.lock().await;
        let id = jobs.keys().next_back().map_or(1, |u| u + 1);
        jobs.insert(
            id,
            Registro {
                job: Job {
                    id,
                    tipo: novo.tipo,
                    payload: novo.payload,
                    tentativas: 0,
                },
                situacao: Situacao::NaFila,
            },
        );
        Ok(id)
    }

    async fn reservar(&self) -> Result<Option<Job>, ErroFila> {
        let mut jobs = self.jobs.lock().await;
        let Some(registro) = jobs.values_mut().find(|r| r.situacao == Situacao::NaFila) else {
            return Ok(None);
        };
        registro.situacao = Situacao::Rodando;
        registro.job.tentativas += 1;
        Ok(Some(registro.job.clone()))
    }

    async fn concluir(&self, id: i64) -> Result<(), ErroFila> {
        if let Some(r) = self.jobs.lock().await.get_mut(&id) {
            r.situacao = Situacao::Ok;
        }
        Ok(())
    }

    async fn falhar(&self, id: i64, erro: &str) -> Result<(), ErroFila> {
        if let Some(r) = self.jobs.lock().await.get_mut(&id) {
            r.situacao = if r.job.tentativas >= self.max_tentativas {
                Situacao::Erro(erro.to_owned())
            } else {
                Situacao::NaFila
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::TipoJob;
    use serde_json::json;

    fn novo() -> NovoJob {
        NovoJob {
            tipo: TipoJob::Recalculo,
            payload: json!({ "empresa_id": "e1" }),
        }
    }

    #[tokio::test]
    async fn reserva_conclui_e_esvazia() {
        let fila = FilaMemoria::new(3);
        let id = fila.enfileirar(novo()).await.expect("enfileira");
        let job = fila.reservar().await.expect("reserva").expect("tem job");
        assert_eq!(job.id, id);
        assert_eq!(job.tentativas, 1);
        assert!(fila.reservar().await.expect("reserva").is_none());
        fila.concluir(id).await.expect("conclui");
        assert_eq!(fila.situacao(id).await, Some(Situacao::Ok));
    }

    #[tokio::test]
    async fn falha_volta_para_a_fila_ate_o_limite() {
        let fila = FilaMemoria::new(2);
        let id = fila.enfileirar(novo()).await.expect("enfileira");

        fila.reservar().await.expect("reserva");
        fila.falhar(id, "primeira").await.expect("falha");
        assert_eq!(fila.situacao(id).await, Some(Situacao::NaFila));

        let job = fila.reservar().await.expect("reserva").expect("tem job");
        assert_eq!(job.tentativas, 2);
        fila.falhar(id, "segunda").await.expect("falha");
        assert_eq!(
            fila.situacao(id).await,
            Some(Situacao::Erro("segunda".into()))
        );
    }

    #[test]
    fn tipo_vai_e_volta_como_texto() {
        for tipo in [
            TipoJob::Importacao,
            TipoJob::Recalculo,
            TipoJob::Relatorio,
            TipoJob::Expurgo,
        ] {
            assert_eq!(tipo.como_texto().parse::<TipoJob>().ok(), Some(tipo));
        }
        assert!("outro".parse::<TipoJob>().is_err());
    }
}
