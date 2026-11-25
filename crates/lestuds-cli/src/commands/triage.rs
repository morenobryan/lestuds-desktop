//! The `triage` subcommand: move an inbox item into a section lane.

use std::process::ExitCode;
use std::str::FromStr;

use anyhow::{bail, Context};
use lestuds_core::{apply, Clock, ItemEvent, ItemId, ItemState, SystemClock, UuidGen};
use lestuds_store::Store;

use crate::paths;

/// Arguments for `lestuds triage`.
#[derive(Debug, clap::Args)]
pub struct TriageArgs {
    /// The id of the item to triage.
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
    let id =
        ItemId::from_str(&args.id).map_err(|_| anyhow::anyhow!("invalid item id: {}", args.id))?;

    let home = paths::resolve_home();
    let mut store = Store::open(&paths::database_path(&home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let Some(mut item) = store.get_item(id).context("load the item")? else {
        bail!("no item with id: {id}");
    };

    if item.state != ItemState::Inbox {
        bail!("only inbox items can be triaged, not {:?}", item.state);
    }

    let now = SystemClock.now();
    let mut ids = UuidGen;
    let section = store
        .ensure_section(&args.section, &mut ids, now)
        .context("create the section")?;

    item.section_id = Some(section.id);
    if let Some(minutes) = args.est {
        item.est_minutes = Some(minutes);
    }
    apply(&mut item, ItemEvent::Triage, now).context("triage the item")?;
    store.update_item(&item).context("save the item")?;

    match args.est {
        Some(minutes) => println!("triaged {} -> {} (est {minutes}m)", item.id, section.name),
        None => println!("triaged {} -> {}", item.id, section.name),
    }

    Ok(ExitCode::SUCCESS)
}
