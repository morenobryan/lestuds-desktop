//! The `search` subcommand: full-text search over titles and extracted bodies.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use lestuds_store::Store;

use crate::api_client::{ApiClient, CliTransport};
use crate::commands::id_prefix;
use crate::paths;

/// Number of matches shown when `--limit` is not given.
const DEFAULT_LIMIT: u32 = 20;

/// Arguments for `lestuds search`.
#[derive(Debug, clap::Args)]
pub struct SearchArgs {
    /// The text to search for.
    pub query: String,

    /// Maximum number of matches to show.
    #[arg(long, default_value_t = DEFAULT_LIMIT)]
    pub limit: u32,
}

/// Run `lestuds search`, returning the process exit code.
///
/// # Errors
///
/// Returns an error for any storage failure while opening, migrating or
/// searching. An empty result set is not an error: it prints `no matches`.
pub fn run(args: &SearchArgs) -> anyhow::Result<ExitCode> {
    let home = paths::resolve_home()?;
    match CliTransport::select(&home)? {
        CliTransport::Http(client) => run_http(&client, args),
        CliTransport::Direct => run_direct(&home, args),
    }
}

/// Search through the running API, printing the documented hit shape.
fn run_http(client: &ApiClient, args: &SearchArgs) -> anyhow::Result<ExitCode> {
    let hits = client.search(&args.query, args.limit).context("search")?;

    if hits.is_empty() {
        println!("no matches");
        return Ok(ExitCode::SUCCESS);
    }

    for hit in &hits {
        println!("{}  {}", id_prefix(&hit.item.id), hit.item.title);
        println!("  {}", hit.snippet);
    }

    Ok(ExitCode::SUCCESS)
}

/// The original direct-SQLite search, unchanged for fallback.
fn run_direct(home: &Path, args: &SearchArgs) -> anyhow::Result<ExitCode> {
    let mut store = Store::open(&paths::database_path(home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let hits = store.search(&args.query, args.limit).context("search")?;

    if hits.is_empty() {
        println!("no matches");
        return Ok(ExitCode::SUCCESS);
    }

    for hit in &hits {
        println!("{}  {}", id_prefix(&hit.item_id), hit.title);
        println!("  {}", lestuds_store::bracket_snippet(&hit.snippet));
    }

    Ok(ExitCode::SUCCESS)
}
