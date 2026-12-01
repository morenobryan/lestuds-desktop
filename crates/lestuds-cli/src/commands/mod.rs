//! CLI subcommand implementations.

pub mod add;
pub mod audit;
pub mod backup;
pub mod export;
pub mod list;
pub mod search;
pub mod serve;
pub mod suggest;
pub mod triage;

use std::path::Path;

use anyhow::Context;
use lestuds_core::{ItemId, Section, SectionId};
use lestuds_store::Store;

/// Open an existing store for a command that must never create one.
///
/// `Store::open` creates a missing database, which is right for `add` and
/// `serve` but wrong for `backup` and `export`: a mistyped `LESTUDS_HOME` must
/// fail loudly instead of silently producing an empty database and an empty
/// backup or export. [`Store::open_existing`] closes the old
/// check-then-create window because the open itself refuses a missing file.
///
/// # Errors
///
/// Returns an actionable error naming the missing path, or the underlying
/// error when an existing database cannot be opened or migrated.
pub fn open_existing_database(home: &Path) -> anyhow::Result<Store> {
    let path = lestuds_store::paths::database_path(home);
    let mut store = match Store::open_existing(&path) {
        Ok(store) => store,
        Err(error) if !path.exists() => {
            return Err(error).context(format!(
                "no lestuds database at {} (set LESTUDS_HOME?)",
                path.display()
            ));
        }
        Err(error) => return Err(error).context("open the database"),
    };
    store.migrate().context("migrate the database")?;
    Ok(store)
}

/// The eight-character id prefix shown in `list` and `search` output, truncated
/// from the item id's [`Display`](std::fmt::Display) form on a character boundary.
#[must_use]
pub fn id_prefix(id: &ItemId) -> String {
    id.to_string().chars().take(8).collect()
}

/// Resolve a section name to its id, matching the trimmed, lowercased name.
#[must_use]
pub fn resolve_section(sections: &[Section], name: &str) -> Option<SectionId> {
    let key = name.trim().to_lowercase();
    sections
        .iter()
        .find(|section| section.name.trim().to_lowercase() == key)
        .map(|section| section.id)
}
