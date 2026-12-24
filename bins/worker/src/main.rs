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
//! - `worker dev-settings`: shows or changes the settings of the dev office or of a company.

use std::path::PathBuf;

use chrono::NaiveDate;
use rust_decimal::Decimal;

use anyhow::{Context, bail};
use bytes::Bytes;
use clap::{Args, Parser, Subcommand, ValueEnum};
use db::PgPool;
use db::settings::SettingsScope;
use engine::{
    CreditBalance, Fraction, HybridBase, Money, RateReduction, ReducedSales, SaleCfop, SaleCfops,
    SettingsOverride, SimplesRegime, TaxRate, TestPeriodCredit,
};
use job_queue::{JobKind, JobQueue, NewJob, PgJobQueue};
use storage::{BlobStore, S3Config};
use tokio::sync::watch;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;
use worker::decision;
use worker::safe_zip::ZipLimits;
use worker::settings;
use worker::tasks::Tasks;
use worker::tasks::comparison::{self, RecalculationPayload};
use worker::tasks::import::{self, ImportPayload};
use worker::tasks::report;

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
    /// Load a legal rule set from a JSON file, not validated.
    LoadRules {
        #[arg(long)]
        file: PathBuf,
        /// Version this one takes the place of, when both cover the same dates.
        #[arg(long)]
        replaces: Option<String>,
    },
    /// Record that an accountant checked every number of a rule set. Its content is locked.
    ValidateRules {
        #[arg(long)]
        version: String,
        /// Name and CRC of the accountant.
        #[arg(long)]
        by: String,
        /// Date of the signed document (YYYY-MM-DD).
        #[arg(long)]
        on: NaiveDate,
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
        /// Apply the rules in force on this date instead of the period's, to decide a coming
        /// semester from past invoices (YYYY-MM-DD).
        #[arg(long)]
        rules_on: Option<NaiveDate>,
        /// Domestic RBT12 typed by the accountant, without exports; without it, computed from
        /// the invoices.
        #[arg(long)]
        rbt12: Option<Decimal>,
        /// Day the company was opened, as in its CNPJ registration (YYYY-MM-DD). Without it, a
        /// new company is treated as an old one with missing invoices.
        #[arg(long)]
        activity_start: Option<NaiveDate>,
        /// Run right away instead of leaving it for a running worker.
        #[arg(long)]
        now: bool,
    },
    /// Show the settings of the dev office or of a company, or change them.
    DevSettings(DevSettingsArgs),
    /// Record the regime the accountant chose for a semester, or list the decisions.
    DevDecide(DevDecideArgs),
    /// Generate the PDF report of a comparison, right away.
    DevReport {
        /// Company CNPJ, digits only.
        #[arg(long)]
        cnpj: String,
        /// Comparison to report; without it, the company's latest one.
        #[arg(long)]
        calculation: Option<Uuid>,
        /// Also save the PDF in this file.
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Args)]
struct DevDecideArgs {
    /// Company CNPJ, digits only.
    #[arg(long)]
    cnpj: String,
    /// The regime chosen. Without it, only lists the decisions.
    #[arg(long, requires = "by", requires = "reason")]
    regime: Option<RegimeArg>,
    /// Comparison the decision is based on; without it, the company's latest one. The decision
    /// applies to the semester that comparison was made for.
    #[arg(long, requires = "regime")]
    calculation: Option<Uuid>,
    /// Who decided.
    #[arg(long, requires = "regime")]
    by: Option<String>,
    /// Why.
    #[arg(long, requires = "regime")]
    reason: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum RegimeArg {
    Pure,
    Hybrid,
}

#[derive(Args)]
struct DevSettingsArgs {
    /// Company CNPJ, digits only. Without it, the office's default for every company.
    #[arg(long)]
    cnpj: Option<String>,
    /// Whether ICMS and ISS leave the hybrid regime's CBS and IBS base.
    #[arg(long)]
    hybrid_base: Option<HybridBaseArg>,
    /// CFOPs that count as sales, separated by comma or space, or `all`.
    #[arg(long, num_args = 1.., value_delimiter = ',')]
    sale_cfops: Option<Vec<String>>,
    /// Credit of purchases issued while CBS and IBS were being tested.
    #[arg(long)]
    test_period_credit: Option<TestPeriodCreditArg>,
    /// Credit estimated for Simples suppliers in the test period, in percent of the invoice
    /// (`1.5` = 1.5%).
    #[arg(long)]
    simples_supplier_credit_percent: Option<Decimal>,
    /// Smallest yearly gain, in reais, that justifies recommending the hybrid regime.
    #[arg(long)]
    minimum_annual_gain: Option<Decimal>,
    /// Smallest share of the typed RBT12, in percent, that the period's sales must reach in a
    /// year. Below it the confidence is low, because invoices are probably missing.
    #[arg(long)]
    minimum_sales_coverage_percent: Option<Decimal>,
    /// RBT12, in reais, from which to warn that the revenue sublimit is near.
    #[arg(long)]
    sublimit_alert_from: Option<Decimal>,
    /// Share of the domestic sales, in percent, under each CBS and IBS rate reduction, separated
    /// by comma or space, or `none`. Example: `essential-items=40 zero-rated=10`. The kinds are
    /// regulated-professions, essential-items and zero-rated; the rest pays the full rate.
    #[arg(long, num_args = 1.., value_delimiter = ',')]
    reduced_sales: Option<Vec<String>>,
    /// Hybrid credits above the CBS and IBS owed: money the company gets, or nothing.
    #[arg(long)]
    credit_balance: Option<CreditBalanceArg>,
    /// Drop the choice made at this level and inherit it again.
    #[arg(long, num_args = 1.., value_delimiter = ',')]
    inherit: Vec<SettingArg>,
    /// Who is making the change. Required to change anything.
    #[arg(long)]
    by: Option<String>,
    /// Why. Required to change anything.
    #[arg(long)]
    reason: Option<String>,
}

#[derive(Clone, Copy, ValueEnum)]
enum HybridBaseArg {
    FullAmount,
    ExcludingIcmsIss,
}

#[derive(Clone, Copy, ValueEnum)]
enum TestPeriodCreditArg {
    AsShown,
    Convert,
    ConvertAndEstimate,
}

#[derive(Clone, Copy, ValueEnum)]
enum CreditBalanceArg {
    CountAsGain,
    Ignore,
}

#[derive(Clone, Copy, ValueEnum)]
enum SettingArg {
    HybridBase,
    SaleCfops,
    TestPeriodCredit,
    SimplesSupplierCreditPercent,
    MinimumAnnualGain,
    MinimumSalesCoveragePercent,
    SublimitAlertFrom,
    ReducedSales,
    CreditBalance,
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
        Command::LoadRules { file, replaces } => {
            let json = tokio::fs::read_to_string(&file)
                .await
                .with_context(|| format!("read {}", file.display()))?;
            let set = comparison::load_rules(&pool, &json, replaces.as_deref()).await?;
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
        Command::ValidateRules { version, by, on } => {
            let set = comparison::validate_rules(&pool, &version, &by, on).await?;
            println!(
                "rule set {} validated by {} on {on}; its content can no longer change",
                set.version,
                by.trim()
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
            rules_on,
            rbt12,
            activity_start,
            now,
        } => {
            let company = dev_company(&pool, &cnpj).await?;
            db::companies::set_rbt12(&pool, company.id, rbt12).await?;
            db::companies::set_activity_start(&pool, company.id, activity_start).await?;
            let payload = RecalculationPayload {
                company_id: company.id,
                period_from: from,
                period_to: to,
                rules_on,
            };
            dev_compare(pool, payload, now).await
        }
        Command::DevSettings(args) => dev_settings(pool, args).await,
        Command::DevDecide(args) => dev_decide(pool, args).await,
        Command::DevReport {
            cnpj,
            calculation,
            out,
        } => dev_report(pool, &cnpj, calculation, out).await,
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

async fn dev_compare(pool: PgPool, payload: RecalculationPayload, now: bool) -> anyhow::Result<()> {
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

async fn dev_report(
    pool: PgPool,
    cnpj: &str,
    calculation: Option<Uuid>,
    out: Option<PathBuf>,
) -> anyhow::Result<()> {
    let company = dev_company(&pool, cnpj).await?;
    let calculation_id = match calculation {
        Some(id) => id,
        None => latest_comparison_id(&pool, company.id).await?,
    };
    let store = BlobStore::s3(&S3Config::from_env()?)?;
    let stored = report::run(&pool, &store, calculation_id).await?;
    println!("report stored as {}", stored.key);
    let link = store
        .presigned_get_url(&stored.key, report::LINK_TTL)
        .await?;
    println!("link, valid for 24 hours: {link}");
    if let Some(path) = out {
        tokio::fs::write(&path, &stored.pdf)
            .await
            .with_context(|| format!("write {}", path.display()))?;
        println!("saved in {}", path.display());
    }
    Ok(())
}

async fn latest_comparison_id(pool: &PgPool, company_id: Uuid) -> anyhow::Result<Uuid> {
    Ok(db::comparison::latest_comparison(pool, company_id)
        .await?
        .context("the company has no comparison; run dev-compare first")?
        .id)
}

async fn dev_decide(pool: PgPool, args: DevDecideArgs) -> anyhow::Result<()> {
    let company = dev_company(&pool, &args.cnpj).await?;
    if let (Some(regime), Some(by), Some(reason)) = (args.regime, &args.by, &args.reason) {
        let calculation_id = match args.calculation {
            Some(id) => id,
            None => latest_comparison_id(&pool, company.id).await?,
        };
        let regime = match regime {
            RegimeArg::Pure => SimplesRegime::Pure,
            RegimeArg::Hybrid => SimplesRegime::Hybrid,
        };
        decision::decide(&pool, company.id, calculation_id, regime, by, reason).await?;
        println!("decision recorded");
    }
    let decisions = decision::history(&pool, company.id).await?;
    println!("{}", serde_json::to_string_pretty(&decisions)?);
    Ok(())
}

/// `essential-items=40` → the reduction and the share of the sales under it.
fn reduced_share(text: &str) -> anyhow::Result<(RateReduction, Fraction)> {
    let parsed = text.trim().split_once('=').and_then(|(kind, percent)| {
        let kind = RateReduction::from_code(&kind.replace('-', "_"))?;
        let percent: Decimal = percent.parse().ok()?;
        Some((kind, percent))
    });
    let (kind, percent) = parsed.with_context(|| {
        format!("--reduced-sales: {text:?} is not a pair like essential-items=40")
    })?;
    Ok((kind, Fraction::from_percent(percent)?))
}

impl DevSettingsArgs {
    /// The choices on the command line, checked before anything is written.
    fn choices(&self) -> anyhow::Result<SettingsOverride> {
        let sale_cfops = match self.sale_cfops.as_deref() {
            None => None,
            Some([only]) if only == "all" => Some(SaleCfops::All),
            Some(list) => Some(SaleCfops::Only(
                list.iter()
                    .map(|cfop| SaleCfop::try_from(cfop.trim().to_owned()))
                    .collect::<Result<_, _>>()?,
            )),
        };
        let reduced_sales = match self.reduced_sales.as_deref() {
            None => None,
            Some([only]) if only == "none" => Some(ReducedSales::default()),
            Some(list) => {
                let shares: Vec<_> = list
                    .iter()
                    .map(|text| reduced_share(text))
                    .collect::<anyhow::Result<_>>()?;
                Some(ReducedSales::new(shares)?)
            }
        };
        Ok(SettingsOverride {
            hybrid_base: self.hybrid_base.map(|arg| match arg {
                HybridBaseArg::FullAmount => HybridBase::FullAmount,
                HybridBaseArg::ExcludingIcmsIss => HybridBase::ExcludingIcmsIss,
            }),
            sale_cfops,
            test_period_credit: self.test_period_credit.map(|arg| match arg {
                TestPeriodCreditArg::AsShown => TestPeriodCredit::AsShown,
                TestPeriodCreditArg::Convert => TestPeriodCredit::Convert,
                TestPeriodCreditArg::ConvertAndEstimate => TestPeriodCredit::ConvertAndEstimate,
            }),
            simples_supplier_credit_rate: self
                .simples_supplier_credit_percent
                .map(TaxRate::from_percent)
                .transpose()?,
            minimum_annual_gain: self.minimum_annual_gain.map(Money::new),
            minimum_sales_coverage: self
                .minimum_sales_coverage_percent
                .map(Fraction::from_percent)
                .transpose()?,
            sublimit_alert_from: self.sublimit_alert_from.map(Money::new),
            reduced_sales,
            credit_balance: self.credit_balance.map(|arg| match arg {
                CreditBalanceArg::CountAsGain => CreditBalance::CountAsGain,
                CreditBalanceArg::Ignore => CreditBalance::Ignore,
            }),
        })
    }
}

async fn dev_settings(pool: PgPool, args: DevSettingsArgs) -> anyhow::Result<()> {
    let company = match &args.cnpj {
        Some(cnpj) => Some(dev_company(&pool, cnpj).await?),
        None => None,
    };
    let scope = match &company {
        Some(company) => settings::company_scope(company),
        None => SettingsScope {
            office_id: db::companies::find_or_create_office(&pool, DEV_OFFICE).await?,
            company_id: None,
        },
    };

    let choices = args.choices()?;
    if choices != SettingsOverride::default() || !args.inherit.is_empty() {
        let (Some(by), Some(reason)) = (&args.by, &args.reason) else {
            bail!("a change needs --by and --reason");
        };
        let changed = settings::change(&pool, scope, by, reason, |current| {
            for setting in &args.inherit {
                match setting {
                    SettingArg::HybridBase => current.hybrid_base = None,
                    SettingArg::SaleCfops => current.sale_cfops = None,
                    SettingArg::TestPeriodCredit => current.test_period_credit = None,
                    SettingArg::SimplesSupplierCreditPercent => {
                        current.simples_supplier_credit_rate = None;
                    }
                    SettingArg::MinimumAnnualGain => current.minimum_annual_gain = None,
                    SettingArg::MinimumSalesCoveragePercent => {
                        current.minimum_sales_coverage = None;
                    }
                    SettingArg::SublimitAlertFrom => current.sublimit_alert_from = None,
                    SettingArg::ReducedSales => current.reduced_sales = None,
                    SettingArg::CreditBalance => current.credit_balance = None,
                }
            }
            current.merge(choices);
        })
        .await?;
        println!(
            "{}",
            if changed.is_some() {
                "settings changed"
            } else {
                "nothing to change"
            }
        );
    }

    let history: Vec<_> = settings::history(&pool, scope)
        .await?
        .into_iter()
        .map(|change| {
            serde_json::json!({
                "at": change.created_at,
                "by": change.changed_by,
                "reason": change.reason,
                "settings": change.settings,
            })
        })
        .collect();
    let mut shown = serde_json::json!({
        "chosen_here": settings::chosen(&pool, scope).await?,
        "history": history,
    });
    if let Some(company) = &company {
        shown["effective"] = serde_json::to_value(settings::effective(&pool, company).await?)?;
    }
    println!("{}", serde_json::to_string_pretty(&shown)?);
    Ok(())
}
