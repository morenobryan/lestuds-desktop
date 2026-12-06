//! In-process change notifications for the desktop app.
//!
//! The API broadcasts an event after a successful mutation: capture, triage, complete,
//! snooze, progress, capture undo (`Deleted`), item metadata update (`MetadataUpdated`), section creation, a
//! freshness proposal or run change (`ReviewProposed`) or a review decision
//! (`ReviewDecided`). The extraction loop also emits `Extracted` after a pass that
//! processed work. The app subscribes and refreshes the current view without polling.

use lestuds_core::{ItemId, SectionId};

/// What changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// A capture created or returned an item.
    Captured,
    /// An item was filed into a section.
    Triaged,
    /// An item was marked done.
    Completed,
    /// Reading progress was written.
    Progressed,
    /// An item was snoozed.
    Snoozed,
    /// A section was created.
    SectionCreated,
    /// An item was deleted: the extension's undo of a just-saved capture.
    Deleted,
    /// Item metadata was edited.
    MetadataUpdated,
    /// The extraction worker completed a pass that processed work.
    Extracted,
    /// Freshness proposals arrived or a run changed state: a suggestion or audit
    /// batch was recorded, or a run was created or finished. The app refreshes the
    /// review queue and its run notice.
    ReviewProposed,
    /// A freshness suggestion or audit verdict was decided: accepted, rejected or
    /// dismissed. The app refreshes the review queue and any affected lanes.
    ReviewDecided,
}

/// A successful mutation worth refreshing for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeEvent {
    /// The kind of mutation.
    pub kind: ChangeKind,
    /// The item affected, when the mutation concerns one.
    pub item_id: Option<ItemId>,
    /// The section affected, when the mutation concerns one.
    pub section_id: Option<SectionId>,
}

impl ChangeEvent {
    /// An event with no target yet.
    #[must_use]
    pub const fn new(kind: ChangeKind) -> Self {
        Self {
            kind,
            item_id: None,
            section_id: None,
        }
    }

    /// Attach the affected item.
    #[must_use]
    pub const fn for_item(mut self, item_id: ItemId) -> Self {
        self.item_id = Some(item_id);
        self
    }

    /// Attach the affected section.
    #[must_use]
    pub const fn for_section(mut self, section_id: SectionId) -> Self {
        self.section_id = Some(section_id);
        self
    }
}
