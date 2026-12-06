//! The short-lived ledger of captures this process created, and the one route
//! that may delete from it.
//!
//! The paired extension token must not become a general "delete anything"
//! capability. `POST /api/v1/captures/{id}/undo` therefore only ever deletes an
//! item that (a) the capture route itself created in this process, (b) within
//! the undo window, (c) while the item is still exactly as the capture left it.
//! The ledger is the proof of (a): a save that matched an existing item, an item
//! made by the CLI or app, or one captured before a restart is never in it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use lestuds_core::{ItemId, SectionId};
use time::{Duration, OffsetDateTime};

/// How long after a capture its undo stays available.
pub const UNDO_WINDOW: Duration = Duration::minutes(2);

/// Upper bound on remembered captures, so a flood of saves cannot grow it.
const MAX_ENTRIES: usize = 256;

/// What a capture left behind, which the undo compares against.
#[derive(Debug, Clone, Copy)]
struct CaptureRecord {
    at: OffsetDateTime,
    section_id: Option<SectionId>,
    priority: f64,
}

/// Captures created by this process that may still be undone.
#[derive(Debug, Clone, Default)]
pub struct CaptureLedger {
    entries: Arc<Mutex<HashMap<ItemId, CaptureRecord>>>,
}

/// What an undo must still find on the item.
#[derive(Debug, Clone, Copy)]
pub struct UndoExpectation {
    /// The lane the capture filed into; `None` means the inbox.
    pub section_id: Option<SectionId>,
    /// The priority the capture gave it.
    pub priority: f64,
}

impl CaptureLedger {
    /// Remember a capture that just created `id`.
    pub fn record(
        &self,
        id: ItemId,
        section_id: Option<SectionId>,
        priority: f64,
        now: OffsetDateTime,
    ) {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|_, record| now - record.at <= UNDO_WINDOW);
        if entries.len() >= MAX_ENTRIES {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, record)| record.at)
                .map(|(id, _)| *id)
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            id,
            CaptureRecord {
                at: now,
                section_id,
                priority,
            },
        );
    }

    /// Take the record for `id`, if it is still inside the window. An undo gets
    /// one attempt: the record is gone whether or not the delete then succeeds.
    pub fn take(&self, id: ItemId, now: OffsetDateTime) -> Option<UndoExpectation> {
        let record = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)?;
        (now - record.at <= UNDO_WINDOW).then_some(UndoExpectation {
            section_id: record.section_id,
            priority: record.priority,
        })
    }
}
