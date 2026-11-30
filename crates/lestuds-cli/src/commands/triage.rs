//! The `triage` subcommand: move an inbox item into a section lane.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use lestuds_core::{Clock, SystemClock, UuidGen};
use lestuds_store::{config::Config, Store, StoreError};

use crate::api_client::{ApiClient, CliTransport};
use crate::paths;

/// Arguments for `lestuds triage`.
#[derive(Debug, clap::Args)]
pub struct TriageArgs {
    /// The full UUID or an unambiguous UUID prefix of the item to triage.
    pub id: String,

    /// The section to move the item into, created if it does not exist.
    #[arg(long)]
    pub section: String,

    /// Estimated consumption minutes.
    #[arg(long)]
    pub est: Option<u32>,
}

/// Run `lestuds triage`, returning the process exit code.
///
/// # Errors
///
/// Returns an error for a malformed id, an item that does not exist, an item
/// that is not in the inbox, or any storage failure while opening, migrating,
/// sectioning or saving.
pub fn run(args: &TriageArgs) -> anyhow::Result<ExitCode> {
    let home = paths::resolve_home()?;
    match CliTransport::select(&home)? {
        CliTransport::Http(client) => run_http(&client, args),
        CliTransport::Direct => run_direct(&home, args),
    }
}

/// Triage through the running API, printing the server-resolved section name.
fn run_http(client: &ApiClient, args: &TriageArgs) -> anyhow::Result<ExitCode> {
    let outcome = client
        .triage(&args.id, &args.section, args.est)
        .context(format!("triage item {}", args.id))?;
    let name = outcome.section.name;

    match args.est {
        Some(minutes) => println!("triaged {} -> {name} (est {minutes}m)", outcome.item.id),
        None => println!("triaged {} -> {name}", outcome.item.id),
    }

    Ok(ExitCode::SUCCESS)
}

/// The original direct-SQLite triage path, unchanged for fallback.
fn run_direct(home: &Path, args: &TriageArgs) -> anyhow::Result<ExitCode> {
    let mut store = Store::open(&paths::database_path(home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let (id, section) = store
        .triage_item(
            &args.id,
            &args.section,
            args.est,
            &UuidGen,
            SystemClock.now(),
        )
        .map_err(|error| match error {
            StoreError::NotFound => anyhow::anyhow!("no item with id: {}", args.id),
            StoreError::Transition(_) => {
                anyhow::Error::new(error).context("only inbox items can be triaged")
            }
            _ => anyhow::Error::new(error).context(format!("triage item {}", args.id)),
        })?;
    let name = section.name;
    remember_default_section(home, section.id);

    match args.est {
        Some(minutes) => println!("triaged {id} -> {name} (est {minutes}m)"),
        None => println!("triaged {id} -> {name}"),
    }

    Ok(ExitCode::SUCCESS)
}

/// Record a successful lane assignment for later direct auto-file captures.
///
/// Direct mode only runs when no API answers, so no other process owns the
/// shared config; M3 has no OS lockfile.
fn remember_default_section(home: &Path, section: lestuds_core::SectionId) {
    let Ok(mut config) = Config::load(home) else {
        return;
    };
    config.default_section_id = Some(section);
    let _ = config.save(home);
}
