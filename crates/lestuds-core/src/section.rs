//! Section entities.

use serde::{Deserialize, Serialize};

use crate::id::SectionId;

/// The kind of a section, driving the audit policy (§7.5).
///
/// Evergreen sections hold material whose value decays slowly (correctness,
/// link rot), while fast-moving sections hold advice and tools that go stale
/// quickly and are audited more aggressively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SectionKind {
    /// Material that stays correct for a long time; audited for link rot and
    /// correctness, rarely superseded.
    Evergreen,
    /// Advice and tools that go stale quickly; audited for outdated or
    /// superseded content.
    FastMoving,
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
    /// Chosen lane colour index (0..=7), or `None` for the automatic
    /// position colour.
    #[serde(default)]
    pub colour: Option<u8>,
}
