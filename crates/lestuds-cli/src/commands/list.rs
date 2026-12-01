//! The `list` subcommand: show items, newest first.

use std::path::Path;
use std::process::ExitCode;

use anyhow::Context;
use lestuds_core::{ItemState, Section, SectionId};
use lestuds_store::{ItemFilter, Store};

use crate::api_client::{ApiClient, CliTransport, ItemQuery};
use crate::commands::id_prefix;
use crate::paths;

/// Number of items shown per page when `--limit` is not given.
const DEFAULT_LIMIT: u32 = 20;

/// Arguments for `lestuds list`.
#[derive(Debug, clap::Args)]
pub struct ListArgs {
    /// Restrict to a single lifecycle state.
    #[arg(long, value_enum)]
    pub state: Option<StateArg>,

    /// Restrict to a single section by name.
    #[arg(long)]
    pub section: Option<String>,

    /// Maximum number of items to show.
    #[arg(long, default_value_t = DEFAULT_LIMIT)]
    pub limit: u32,
}

/// The `--state` values accepted on the command line.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum StateArg {
    /// Newly captured, no section assigned.
    Inbox,
    /// Assigned to a section, waiting to be consumed.
    Queued,
    /// Currently being consumed.
    Reading,
    /// Fully consumed.
    Done,
    /// Moved out of active use.
    Archived,
}

impl StateArg {
    /// Map the CLI value to the core [`ItemState`].
    const fn to_state(self) -> ItemState {
        match self {
            Self::Inbox => ItemState::Inbox,
            Self::Queued => ItemState::Queued,
            Self::Reading => ItemState::Reading,
            Self::Done => ItemState::Done,
            Self::Archived => ItemState::Archived,
        }
    }
}

/// Run `lestuds list`, returning the process exit code.
///
/// # Errors
///
/// Returns an error for an unknown section name, or for any storage failure
/// while opening, migrating or listing.
pub fn run(args: &ListArgs) -> anyhow::Result<ExitCode> {
    let home = paths::resolve_home()?;
    match CliTransport::select(&home)? {
        CliTransport::Http(client) => run_http(&client, args),
        CliTransport::Direct => run_direct(&home, args),
    }
}

/// List through the running API, resolving section names with its sections.
fn run_http(client: &ApiClient, args: &ListArgs) -> anyhow::Result<ExitCode> {
    let sections = client.sections().context("list sections")?;
    let section_id = match &args.section {
        Some(name) => Some(
            resolve_section(&sections, name)
                .ok_or_else(|| anyhow::anyhow!("unknown section: {name}"))?,
        ),
        None => None,
    };

    let items = client
        .items(ItemQuery {
            state: args.state.map(StateArg::to_state),
            section: section_id,
            limit: args.limit,
        })
        .context("list items")?;

    for item in &items {
        println!(
            "{}",
            format_row(
                &id_prefix(&item.id),
                state_name(item.state),
                section_name(&sections, item.section_id).unwrap_or("—"),
                item.est_minutes,
                &item.title,
            )
        );
    }

    Ok(ExitCode::SUCCESS)
}

/// The original direct-SQLite listing, unchanged for fallback.
fn run_direct(home: &Path, args: &ListArgs) -> anyhow::Result<ExitCode> {
    let mut store = Store::open(&paths::database_path(home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let sections = store.list_sections().context("list sections")?;

    let section_id = match &args.section {
        Some(name) => Some(
            resolve_section(&sections, name)
                .ok_or_else(|| anyhow::anyhow!("unknown section: {name}"))?,
        ),
        None => None,
    };

    let filter = ItemFilter {
        state: args.state.map(StateArg::to_state),
        section: section_id,
        limit: args.limit,
        ..ItemFilter::default()
    };

    let page = store.list_items(&filter).context("list items")?;

    for item in &page.items {
        println!(
            "{}",
            format_row(
                &id_prefix(&item.id),
                state_name(item.state),
                section_name(&sections, item.section_id).unwrap_or("—"),
                item.est_minutes,
                &item.title,
            )
        );
    }

    Ok(ExitCode::SUCCESS)
}

/// Resolve a section name to its id, matching the trimmed, lowercased name.
fn resolve_section(sections: &[Section], name: &str) -> Option<SectionId> {
    let key = name.trim().to_lowercase();
    sections
        .iter()
        .find(|s| s.name.trim().to_lowercase() == key)
        .map(|s| s.id)
}

/// The display name of a section id, looked up in the loaded sections.
fn section_name(sections: &[Section], id: Option<SectionId>) -> Option<&str> {
    let id = id?;
    sections
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.name.as_str())
}

/// The lowercase label for a lifecycle state.
const fn state_name(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

/// Render one item as a fixed-width list row.
fn format_row(
    id: &str,
    state: &str,
    section: &str,
    est_minutes: Option<u32>,
    title: &str,
) -> String {
    let est = est_minutes.map_or_else(|| "?".to_string(), |m| m.to_string());
    format!("{id}  {state:<8}  {section:<16}  {est}m  {title}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use lestuds_core::ItemId;

    #[test]
    fn row_with_all_fields_is_aligned() {
        let line = format_row("12345678", "queued", "AI", Some(12), "A title");
        assert_eq!(line, "12345678  queued    AI                12m  A title");
    }

    #[test]
    fn row_without_section_or_estimate_uses_placeholders() {
        let line = format_row("12345678", "inbox", "—", None, "A title");
        assert_eq!(line, "12345678  inbox     —                 ?m  A title");
    }

    #[test]
    fn id_prefix_truncates_on_a_character_boundary() {
        let id = ItemId::new();
        assert_eq!(
            id_prefix(&id),
            id.to_string().chars().take(8).collect::<String>()
        );
        assert_eq!(id_prefix(&id).chars().count(), 8);
    }
}
