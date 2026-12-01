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

use std::path::{Path, PathBuf};

use anyhow::bail;
use lestuds_core::{ItemId, Section, SectionId};

/// The data-directory path to use for a command that reads an existing store.
///
/// `Store::open` creates a missing database, which is right for `add` and
/// `serve` but wrong for `backup` and `export`: a mistyped `LESTUDS_HOME` must
/// fail loudly instead of silently producing an empty database and an empty
/// backup or export.
///
/// # Errors
///
/// Returns an actionable error naming the missing path when it is not a file.
pub fn existing_database(home: &Path) -> anyhow::Result<PathBuf> {
    let path = lestuds_store::paths::database_path(home);
    if !path.is_file() {
        bail!(
            "no lestuds database at {} (set LESTUDS_HOME?)",
            path.display()
        );
    }
    Ok(path)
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
