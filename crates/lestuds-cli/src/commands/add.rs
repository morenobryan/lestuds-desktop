//! The `add` subcommand: capture a URL into the inbox or a section.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use lestuds_core::{
    canonicalize, Clock, ExtractionStatus, Item, ItemId, Medium, NewItem, SystemClock, UuidGen,
};
use lestuds_extract::{run_worker, HttpFetcher};
use lestuds_store::{InsertOutcome, Store};

use crate::api_client::{ApiClient, CaptureOutcome, CaptureRequest, CliTransport};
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

    /// Queue the capture without waiting for extraction.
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

    let home = paths::resolve_home()?;
    match CliTransport::select(&home)? {
        CliTransport::Http(client) => run_http(&client, args),
        CliTransport::Direct => run_direct(&home, args, canonical.url),
    }
}

/// Capture through the running API, polling for extraction unless `--no-fetch`.
fn run_http(client: &ApiClient, args: &AddArgs) -> anyhow::Result<ExitCode> {
    let request = CaptureRequest {
        url: Some(args.url.clone()),
        title: args.title.clone(),
        medium: args.medium.map(medium_of),
        est_minutes: args.est,
        section_name: args.section.clone(),
    };
    match client.capture(&request).context("capture the URL")? {
        CaptureOutcome::Duplicate(existing) => {
            println!("already saved: {existing}");
            if !args.no_fetch {
                // Direct `add` re-arms a duplicate's dead extraction and drains it;
                // the API equivalent is a forced capture followed by the poll.
                let item = client
                    .capture_forced(&request)
                    .context("re-arm extraction")?;
                client
                    .wait_for_extraction(&item.id.to_string(), item)
                    .context("wait for extraction")?;
            }
        }
        CaptureOutcome::Created(item) => {
            let item = if args.no_fetch {
                *item
            } else {
                client
                    .wait_for_extraction(&item.id.to_string(), *item)
                    .context("wait for extraction")?
            };
            let summary = extraction_summary(item.extraction_status, false);
            println!("added {} {summary}", item.id);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The original direct-SQLite capture path, unchanged for fallback.
fn run_direct(home: &Path, args: &AddArgs, canonical_url: String) -> anyhow::Result<ExitCode> {
    let mut store = Store::open(&paths::database_path(home)).context("open the database")?;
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

    let title = args.title.clone().unwrap_or(canonical_url);
    let medium = args.medium.map_or(Medium::Article, medium_of);

    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(args.url.clone()),
            title,
            medium,
            section_id,
            est_minutes: args.est,
        },
        now,
    )
    .context("build the item")?;

    let outcome = store
        .insert_capture(&item, !args.no_fetch)
        .context("save the item and queue extraction")?;
    if !args.no_fetch {
        run_worker(&store, &HttpFetcher, &SystemClock, MAX_JOBS).context("extract content")?;
    }

    match outcome {
        InsertOutcome::Duplicate(existing) => {
            println!("already saved: {existing}");
        }
        InsertOutcome::Created => {
            let (status, retry_pending) = store
                .extraction_state(item.id)
                .context("load extraction status")?;
            let summary = extraction_summary(status, retry_pending);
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

/// The persisted extraction outcome for the captured item.
const fn extraction_summary(status: ExtractionStatus, retry_pending: bool) -> &'static str {
    match status {
        ExtractionStatus::Ok => "ok",
        ExtractionStatus::Failed => "failed",
        ExtractionStatus::Manual => "manual",
        ExtractionStatus::Pending if retry_pending => "retry scheduled",
        ExtractionStatus::Pending => "pending",
    }
}
