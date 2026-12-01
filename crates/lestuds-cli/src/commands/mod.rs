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

use lestuds_core::{ItemId, Section, SectionId};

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
