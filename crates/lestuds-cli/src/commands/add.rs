//! The `add` subcommand: capture a URL into the inbox or a section.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use lestuds_core::{
    canonicalize, Clock, ExtractionStatus, Item, ItemId, Medium, NewItem, SystemClock, UuidGen,
};
use lestuds_extract::{run_worker, HttpFetcher};
use lestuds_store::{config::Config, InsertOutcome, Store};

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
    /// A course (multi-part programme of study).
    Course,
    /// A podcast show or episode.
    Podcast,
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
        ..CaptureRequest::default()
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

/// The original direct-SQLite capture path, used only when no API answers.
///
/// Explicit `--section` captures use the transactional named-section insert, so a
/// duplicate never creates an empty lane. A successful explicit assignment becomes
/// the last-used lane; a section-less capture then honours auto-file exactly like
/// the API.
fn run_direct(home: &Path, args: &AddArgs, canonical_url: String) -> anyhow::Result<ExitCode> {
    let mut store = Store::open(&paths::database_path(home)).context("open the database")?;
    store.migrate().context("migrate the database")?;
    let mut config = Config::load(home).context("load the capture settings")?;

    let now = SystemClock.now();
    let ids = UuidGen;

    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(args.url.clone()),
            title: args.title.clone().unwrap_or(canonical_url),
            medium: args.medium.map_or(Medium::Article, medium_of),
            section_id: None,
            est_minutes: args.est,
        },
        now,
    )
    .context("build the item")?;
    let new_id = item.id;

    // The named insert finds or creates the lane inside the same transaction as
    // the duplicate check, so a duplicate leaves no empty section behind.
    let outcome = if let Some(name) = &args.section {
        let (outcome, section) = store
            .insert_capture_in_named_section(&item, name, !args.no_fetch, &ids, now)
            .context("save the item and queue extraction")?;
        if let (InsertOutcome::Created, Some(section)) = (outcome, section) {
            remember_default_section(home, &mut config, section.id);
        }
        outcome
    } else {
        let destination = config
            .capture_destination(&store)
            .context("resolve the capture destination")?;
        if destination.stale_default.is_some() {
            config.default_section_id = None;
            let _ = config.save(home);
        }
        item.section_id = destination.section_id;
        if item.section_id.is_some() {
            item.state = lestuds_core::ItemState::Queued;
        }
        store
            .insert_capture(&item, !args.no_fetch)
            .context("save the item and queue extraction")?
    };
    if !args.no_fetch {
        run_worker(&store, &HttpFetcher, &SystemClock, MAX_JOBS).context("extract content")?;
    }

    match outcome {
        InsertOutcome::Duplicate(existing) => {
            println!("already saved: {existing}");
        }
        InsertOutcome::Created => {
            let (status, retry_pending) = store
                .extraction_state(new_id)
                .context("load extraction status")?;
            let summary = extraction_summary(status, retry_pending);
            println!("added {new_id} {summary}");
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// Remember a successful explicit lane selection for later auto-file captures.
fn remember_default_section(home: &Path, config: &mut Config, section: lestuds_core::SectionId) {
    config.default_section_id = Some(section);
    let _ = config.save(home);
}

/// Convert the CLI's `--medium` value into the core [`Medium`].
const fn medium_of(arg: MediumArg) -> Medium {
    match arg {
        MediumArg::Article => Medium::Article,
        MediumArg::Paper => Medium::Paper,
        MediumArg::Video => Medium::Video,
        MediumArg::Book => Medium::Book,
        MediumArg::Project => Medium::Project,
        MediumArg::Course => Medium::Course,
        MediumArg::Podcast => Medium::Podcast,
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
