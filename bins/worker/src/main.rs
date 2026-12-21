//! your_own_cfo worker: consumes the job queue and runs import, recalculation,
//! report rendering and XML purge jobs.
//!
//! Commands:
//! - `worker` or `worker run`: apply pending migrations and process jobs until Ctrl+C.
//! - `worker migrate`: apply pending migrations and exit.
//! - `worker dev-import --cnpj ... --zip ...`: development shortcut to import a ZIP
//!   without the API.

use std::path::PathBuf;

use anyhow::{Context, bail};
use bytes::Bytes;
use clap::{Parser, Subcommand};
use db::PgPool;
use job_queue::{JobKind, JobQueue, NewJob, PgJobQueue};
use storage::{BlobStore, S3Config};
use tokio::sync::watch;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use worker::safe_zip::ZipLimits;
use worker::tasks::Tasks;
use worker::tasks::import::{self, ImportPayload};

/// Attempts before a job ends up with status `failed`.
const MAX_ATTEMPTS: i16 = 5;
/// Office that owns companies created by `dev-import`.
const DEV_OFFICE: &str = "Dev office";

#[derive(Parser)]
#[command(about = "your_own_cfo background worker")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Apply pending migrations and process jobs until Ctrl+C (default).
    Run,
    /// Apply pending migrations and exit.
    Migrate,
    /// Import a local ZIP of XMLs for a company, creating the company if needed.
    DevImport {
        /// Company CNPJ, digits only.
        #[arg(long)]
        cnpj: String,
        /// Path to the ZIP file.
        #[arg(long)]
        zip: PathBuf,
        /// Company legal name.
        #[arg(long, default_value = "Dev company")]
        name: String,
        /// Simples Nacional annex (I to V).
        #[arg(long, default_value = "I")]
        annex: String,
        /// Run the import right away instead of leaving it for a running worker.
        #[arg(long)]
        now: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")),
        )
        .init();

    let cli = Cli::parse();
    let url = std::env::var("DATABASE_URL").context("set DATABASE_URL")?;
    let pool = db::connect(&url).await.context("connect to Postgres")?;
    db::migrate(&pool).await.context("apply migrations")?;

    match cli.command.unwrap_or(Command::Run) {
        Command::Migrate => {
            info!("migrations applied");
            Ok(())
        }
        Command::Run => run(pool).await,
        Command::DevImport {
            cnpj,
            zip,
            name,
            annex,
            now,
        } => dev_import(pool, &cnpj, &zip, &name, &annex, now).await,
    }
}

fn blob_store() -> anyhow::Result<BlobStore> {
    Ok(BlobStore::s3(&S3Config::from_env()?)?)
}

async fn run(pool: PgPool) -> anyhow::Result<()> {
    let queue = PgJobQueue::new(pool.clone(), MAX_ATTEMPTS);
    let requeued = queue.requeue_stuck(15).await?;
    if requeued > 0 {
        warn!(
            requeued,
            "jobs stuck in 'running' were put back in the queue"
        );
    }
    let tasks = Tasks {
        pool,
        store: blob_store()?,
        zip_limits: ZipLimits::default(),
    };

    let (signal_stop, stop) = watch::channel(false);
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("stop signal received; finishing the current job before exiting");
            let _ = signal_stop.send(true);
        }
    });

    info!(engine_version = engine::ENGINE_VERSION, "worker started");
    worker::queue_loop::run(&queue, &tasks, stop).await;
    info!("worker stopped");
    Ok(())
}

async fn dev_import(
    pool: PgPool,
    cnpj: &str,
    zip: &PathBuf,
    name: &str,
    annex: &str,
    now: bool,
) -> anyhow::Result<()> {
    if cnpj.len() != 14 || !cnpj.bytes().all(|b| b.is_ascii_digit()) {
        bail!("--cnpj must have exactly 14 digits");
    }
    let bytes = tokio::fs::read(zip)
        .await
        .with_context(|| format!("read {}", zip.display()))?;
    let store = blob_store()?;

    let office_id = db::companies::find_or_create_office(&pool, DEV_OFFICE).await?;
    let company = db::companies::upsert_company(&pool, office_id, cnpj, name, annex).await?;
    let batch = db::imports::create_batch(&pool, company.id).await?;
    store.put(&batch.file_key, Bytes::from(bytes)).await?;
    info!(company = %company.id, batch = %batch.id, "ZIP uploaded");

    if now {
        let counters = import::run(&pool, &store, batch.id, ZipLimits::default()).await?;
        println!("{}", serde_json::to_string_pretty(&counters)?);
        return Ok(());
    }

    let queue = PgJobQueue::new(pool, MAX_ATTEMPTS);
    let job_id = queue
        .enqueue(NewJob {
            kind: JobKind::Import,
            payload: serde_json::to_value(ImportPayload {
                import_batch_id: batch.id,
            })?,
        })
        .await?;
    println!("import batch {} queued as job {job_id}", batch.id);
    Ok(())
}
