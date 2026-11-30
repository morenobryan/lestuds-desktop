//! CLI subcommand implementations.

pub mod add;
pub mod list;
pub mod search;
pub mod serve;
pub mod triage;

use lestuds_core::ItemId;

/// The eight-character id prefix shown in `list` and `search` output, truncated
/// from the item id's [`Display`](std::fmt::Display) form on a character boundary.
#[must_use]
pub fn id_prefix(id: &ItemId) -> String {
    id.to_string().chars().take(8).collect()
}
