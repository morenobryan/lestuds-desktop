//! Section entities.

use serde::{Deserialize, Serialize};

use crate::id::SectionId;

/// The kind of a section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// A reading queue.
    Queue,
    /// A reference collection.
    Reference,
    /// An active project.
    Project,
    /// A long-term archive.
    Archive,
}

/// A user-defined section that items can belong to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    /// Unique identifier.
    pub id: SectionId,
    /// Display name.
    pub name: String,
    /// What role this section plays.
    pub kind: SectionKind,
    /// Ordering position (lower is first).
    pub position: i32,
    /// Whether this section gets special focus treatment.
    pub is_focus: bool,
}
