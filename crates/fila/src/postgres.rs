use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{Postgres, Row, Transaction};

use crate::{ErroFila, Fila, Job, NovoJob};

const SQL_RESERVAR: &str = "
    UPDATE job
       SET status = 'rodando', tentativas = tentativas + 1, atualizado_em = now()
     WHERE id = (
           SELECT id FROM job
            WHERE status = 'na_fila' AND executar_em <= now()
            ORDER BY executar_em, id
            FOR UPDATE SKIP LOCKED
            LIMIT 1)
 RETURNING id, tipo, payload, tentativas";

const SQL_FALHAR: &str = "
    UPDATE job
       SET status = CASE WHEN tentativas >= $3 THEN 'erro' ELSE 'na_fila' END,
           erro = $2,
           executar_em = now() + make_interval(secs => 30 * tentativas),
           atualizado_em = now()
     WHERE id = $1";

/// Fila na tabela `job` (migração `0001_job.sql`).
#[derive(Clone, Debug)]
pub struct FilaPostgres {
    pool: PgPool,
    max_tentativas: i16,
}

impl FilaPostgres {
    pub fn new(pool: PgPool, max_tentativas: i16) -> Self {
        FilaPostgres {
            pool,
            max_tentativas,
        }
    }

    pub async fn conectar(url: &str, max_tentativas: i16) -> Result<Self, ErroFila> {
        let pool = PgPoolOptions::new().max_connections(5).connect(url).await?;
        Ok(FilaPostgres::new(pool, max_tentativas))
    }

    /// Enfileira dentro de uma transação já aberta, junto com outras gravações.
    pub async fn enfileirar_na_transacao(
        tx: &mut Transaction<'_, Postgres>,
        job: NovoJob,
    ) -> Result<i64, ErroFila> {
        let id = sqlx::query("INSERT INTO job (tipo, payload) VALUES ($1, $2) RETURNING id")
            .bind(job.tipo.como_texto())
            .bind(job.payload)
            .fetch_one(&mut **tx)
            .await?
            .try_get("id")?;
        Ok(id)
    }

    /// Devolve à fila tarefas presas em `rodando` (por exemplo, depois de um worker cair).
    pub async fn recuperar_presas(&self, minutos: i32) -> Result<u64, ErroFila> {
        let r = sqlx::query(
            "UPDATE job SET status = 'na_fila', atualizado_em = now()
              WHERE status = 'rodando' AND atualizado_em < now() - make_interval(mins => $1)",
        )
        .bind(minutos)
        .execute(&self.pool)
        .await?;
        Ok(r.rows_affected())
    }
}

impl Fila for FilaPostgres {
    async fn enfileirar(&self, job: NovoJob) -> Result<i64, ErroFila> {
        let id = sqlx::query("INSERT INTO job (tipo, payload) VALUES ($1, $2) RETURNING id")
            .bind(job.tipo.como_texto())
            .bind(job.payload)
            .fetch_one(&self.pool)
            .await?
            .try_get("id")?;
        Ok(id)
    }

    async fn reservar(&self) -> Result<Option<Job>, ErroFila> {
        let Some(linha) = sqlx::query(SQL_RESERVAR).fetch_optional(&self.pool).await? else {
            return Ok(None);
        };
        let tipo: String = linha.try_get("tipo")?;
        Ok(Some(Job {
            id: linha.try_get("id")?,
            tipo: tipo.parse()?,
            payload: linha.try_get("payload")?,
            tentativas: linha.try_get("tentativas")?,
        }))
    }

    async fn concluir(&self, id: i64) -> Result<(), ErroFila> {
        sqlx::query(
            "UPDATE job SET status = 'ok', erro = NULL, atualizado_em = now() WHERE id = $1",
        )
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn falhar(&self, id: i64, erro: &str) -> Result<(), ErroFila> {
        sqlx::query(SQL_FALHAR)
            .bind(id)
            .bind(erro)
            .bind(self.max_tentativas)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
