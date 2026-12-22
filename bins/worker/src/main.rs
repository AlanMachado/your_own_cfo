//! your_own_cfo worker: consumes the job queue and runs import, recalculation,
//! report rendering and XML purge jobs.
//!
//! Commands:
//! - `worker` or `worker run`: apply pending migrations and process jobs until Ctrl+C.
//! - `worker migrate`: apply pending migrations and exit.
//! - `worker load-rules --file ...`: load a legal rule set from a JSON file.
//! - `worker dev-import --cnpj ... --zip ...`: development shortcut to import a ZIP
//!   without the API.
//! - `worker dev-classify` and `worker dev-compare`: development shortcuts to classify a
//!   customer and to run the regime comparison.

use std::path::PathBuf;

use chrono::NaiveDate;
use rust_decimal::Decimal;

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
use worker::tasks::comparison::{self, RecalculationPayload};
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
    /// Load (or replace) a legal rule set from a JSON file.
    LoadRules {
        #[arg(long)]
        file: PathBuf,
    },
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
    /// Mark a CNPJ customer of a dev company as standard or simples regime.
    DevClassify {
        /// Company CNPJ, digits only.
        #[arg(long)]
        cnpj: String,
        /// Customer CNPJ, digits only.
        #[arg(long)]
        customer: String,
        /// `standard` or `simples`.
        #[arg(long)]
        regime: String,
    },
    /// Compare the pure and hybrid regimes for a dev company.
    DevCompare {
        /// Company CNPJ, digits only.
        #[arg(long)]
        cnpj: String,
        /// First day of the period (YYYY-MM-DD).
        #[arg(long)]
        from: NaiveDate,
        /// Last day of the period, inclusive (YYYY-MM-DD).
        #[arg(long)]
        to: NaiveDate,
        /// RBT12 typed by the accountant; without it, computed from the invoices.
        #[arg(long)]
        rbt12: Option<Decimal>,
        /// Run right away instead of leaving it for a running worker.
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
        Command::LoadRules { file } => {
            let json = tokio::fs::read_to_string(&file)
                .await
                .with_context(|| format!("read {}", file.display()))?;
            let set = comparison::load_rules(&pool, &json).await?;
            let state = if set.validated {
                "validated"
            } else {
                "NOT validated"
            };
            println!(
                "rule set {} loaded ({} brackets, {state}), in force from {}",
                set.version,
                set.brackets.len(),
                set.effective_from
            );
            Ok(())
        }
        Command::DevClassify {
            cnpj,
            customer,
            regime,
        } => {
            if !matches!(regime.as_str(), "standard" | "simples") {
                bail!("--regime must be standard or simples");
            }
            check_cnpj(&customer, "--customer")?;
            let company = dev_company(&pool, &cnpj).await?;
            db::comparison::classify_customer(&pool, company.id, &customer, &regime).await?;
            println!("customer {customer} marked as {regime}");
            Ok(())
        }
        Command::DevCompare {
            cnpj,
            from,
            to,
            rbt12,
            now,
        } => dev_compare(pool, &cnpj, from, to, rbt12, now).await,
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
    check_cnpj(cnpj, "--cnpj")?;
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

fn check_cnpj(cnpj: &str, flag: &str) -> anyhow::Result<()> {
    if cnpj.len() != 14 || !cnpj.bytes().all(|b| b.is_ascii_digit()) {
        bail!("{flag} must have exactly 14 digits");
    }
    Ok(())
}

/// The dev office's company with this CNPJ, which `dev-import` creates.
async fn dev_company(pool: &PgPool, cnpj: &str) -> anyhow::Result<db::companies::Company> {
    check_cnpj(cnpj, "--cnpj")?;
    let office_id = db::companies::find_or_create_office(pool, DEV_OFFICE).await?;
    db::companies::find_company(pool, office_id, cnpj)
        .await?
        .with_context(|| format!("no dev company with CNPJ {cnpj}; run dev-import first"))
}

async fn dev_compare(
    pool: PgPool,
    cnpj: &str,
    from: NaiveDate,
    to: NaiveDate,
    rbt12: Option<Decimal>,
    now: bool,
) -> anyhow::Result<()> {
    let company = dev_company(&pool, cnpj).await?;
    db::companies::set_rbt12(&pool, company.id, rbt12).await?;
    let payload = RecalculationPayload {
        company_id: company.id,
        period_from: from,
        period_to: to,
    };

    if now {
        let outcome = comparison::run(&pool, &payload).await?;
        if !outcome.rules_validated {
            println!(
                "ATTENTION: rule set {} is not validated by an accountant",
                outcome.rules_version
            );
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "calculation_id": outcome.calculation_id,
                "rules_version": outcome.rules_version,
                "input": outcome.input,
                "comparison": outcome.comparison,
            }))?
        );
        return Ok(());
    }

    let queue = PgJobQueue::new(pool, MAX_ATTEMPTS);
    let job_id = queue
        .enqueue(NewJob {
            kind: JobKind::Recalculation,
            payload: serde_json::to_value(payload)?,
        })
        .await?;
    println!("comparison queued as job {job_id}");
    Ok(())
}
