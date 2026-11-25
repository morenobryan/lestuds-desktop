//! The `add` subcommand: capture a URL into the inbox or a section.

use std::process::ExitCode;

use anyhow::Context;
use lestuds_core::{canonicalize, Clock, Item, ItemId, Medium, NewItem, SystemClock, UuidGen};
use lestuds_extract::{run_worker, HttpFetcher, WorkerReport};
use lestuds_store::{InsertOutcome, JobKind, Store};

use crate::paths;

/// Maximum jobs drained per `add` invocation.
const MAX_JOBS: usize = 4;

/// Arguments for `lestuds add`.
#[derive(Debug, clap::Args)]
pub struct AddArgs {
    /// The URL to capture.
    pub url: String,

    /// Display title; defaults to the canonical URL.
    #[arg(long)]
    pub title: Option<String>,

    /// The medium of the item.
    #[arg(long, value_enum)]
    pub medium: Option<MediumArg>,

    /// Estimated consumption minutes.
    #[arg(long)]
    pub est: Option<u32>,

    /// Section to queue into, created if it does not exist.
    #[arg(long)]
    pub section: Option<String>,

    /// Capture without fetching or extracting.
    #[arg(long)]
    pub no_fetch: bool,
}

/// The `--medium` values accepted on the command line.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum MediumArg {
    /// A written article.
    Article,
    /// An academic paper.
    Paper,
    /// A video.
    Video,
    /// A book.
    Book,
    /// A project (multi-part work).
    Project,
}

/// Run `lestuds add`, returning the process exit code.
///
/// # Errors
///
/// Returns an error for an un-capturable URL, or for any storage failure while
/// opening, migrating, saving or extracting. A fetch failure is not an error: it
/// is reported in the summary and the item is still saved.
pub fn run(args: &AddArgs) -> anyhow::Result<ExitCode> {
    let canonical = canonicalize(&args.url)?;

    let home = paths::resolve_home();
    let mut store = Store::open(&paths::database_path(&home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let now = SystemClock.now();

    let section_id = match &args.section {
        Some(name) => {
            let mut ids = UuidGen;
            Some(
                store
                    .ensure_section(name, &mut ids, now)
                    .context("create the section")?
                    .id,
            )
        }
        None => None,
    };

    let title = args.title.clone().unwrap_or_else(|| canonical.url.clone());
    let medium = args.medium.map_or(Medium::Article, medium_of);

    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(canonical.url),
            title,
            medium,
            section_id,
            est_minutes: args.est,
        },
        now,
    )
    .context("build the item")?;

    match store.insert_item(&item).context("save the item")? {
        InsertOutcome::Duplicate(existing) => {
            println!("already saved: {existing}");
        }
        InsertOutcome::Created => {
            store
                .enqueue_job(JobKind::Extract, item.id, now)
                .context("queue extraction")?;

            let summary = if args.no_fetch {
                "pending"
            } else {
                let report = run_worker(&store, &HttpFetcher, &SystemClock, MAX_JOBS)
                    .context("extract content")?;
                extraction_summary(&report)
            };

            println!("added {} {summary}", item.id);
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// Convert the CLI's `--medium` value into the core [`Medium`].
const fn medium_of(arg: MediumArg) -> Medium {
    match arg {
        MediumArg::Article => Medium::Article,
        MediumArg::Paper => Medium::Paper,
        MediumArg::Video => Medium::Video,
        MediumArg::Book => Medium::Book,
        MediumArg::Project => Medium::Project,
    }
}

/// The one-word extraction result for the summary line.
const fn extraction_summary(report: &WorkerReport) -> &'static str {
    if report.succeeded > 0 {
        "ok"
    } else if report.dead > 0 || report.retried > 0 {
        "failed"
    } else if report.processed > 0 {
        // A video, book or project is captured and marked `manual` without error.
        "ok"
    } else {
        "pending"
    }
}
