//! Item state machine: transitions and mutation helper.

use thiserror::Error;
use time::OffsetDateTime;

use crate::item::{Item, ItemState};

/// Events that can trigger an item state transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemEvent {
    /// Assign a section and move from Inbox to Queued.
    Triage,
    /// Open an item for reading (Queued -> Reading).
    Open,
    /// Put back a reading item into the queue (Reading -> Queued).
    PutBack,
    /// Mark a queued or reading item as complete.
    Complete,
    /// Archive an item (Queued | Reading | Done -> Archived).
    Archive,
    /// Restore an archived item (Archived -> Queued).
    Unarchive,
    /// Reopen a completed item (Done -> Queued).
    Reopen,
    /// Return a queued, reading, done or archived item to the inbox; also valid in
    /// the inbox. Re-adding a finished item's URL uses this to bring it back.
    ToInbox,
}

/// Errors that can occur during state transitions.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TransitionError {
    /// The transition is not allowed from the current state.
    #[error("illegal transition from {from:?} with event {event:?}")]
    Illegal {
        /// The state the item was in.
        from: ItemState,
        /// The event that was attempted.
        event: ItemEvent,
    },
    /// The transition requires a section assignment, but none exists.
    #[error("transition requires a section assignment")]
    MissingSection,
}

/// Compute the next state given the current state and event.
///
/// This function is total: it returns `Ok(next_state)` for valid transitions
/// or `Err(TransitionError::Illegal)` for invalid ones. It never panics.
///
/// # Errors
///
/// Returns `TransitionError::Illegal` if the event is not valid for the current state.
pub const fn next_state(
    current: ItemState,
    event: ItemEvent,
) -> Result<ItemState, TransitionError> {
    match (current, event) {
        // Inbox transitions
        (ItemState::Inbox, ItemEvent::Triage)
        | (ItemState::Reading, ItemEvent::PutBack)
        | (ItemState::Done, ItemEvent::Reopen)
        | (ItemState::Archived, ItemEvent::Unarchive) => Ok(ItemState::Queued),
        (
            ItemState::Inbox
            | ItemState::Queued
            | ItemState::Reading
            | ItemState::Done
            | ItemState::Archived,
            ItemEvent::ToInbox,
        ) => Ok(ItemState::Inbox),

        // Queued transitions
        (ItemState::Queued, ItemEvent::Open) => Ok(ItemState::Reading),

        (ItemState::Queued | ItemState::Reading, ItemEvent::Complete) => Ok(ItemState::Done),

        // Archive is valid from Queued, Reading, or Done
        (ItemState::Queued | ItemState::Reading | ItemState::Done, ItemEvent::Archive) => {
            Ok(ItemState::Archived)
        }

        // All other combinations are illegal
        (from, event) => Err(TransitionError::Illegal { from, event }),
    }
}

/// Apply an event to an item, updating its state and metadata.
///
/// On success, `updated_at` is always set to `now`. Additional fields are updated
/// based on the event:
/// - `Triage`: requires `section_id.is_some()`, clears `snoozed_until`
/// - `Open`: sets `last_opened_at`, sets `started_at` on first open
/// - `Complete`: sets `finished_at`
/// - `Reopen`: requires `section_id.is_some()`, clears `finished_at` and `snoozed_until`
/// - `Unarchive`: requires `section_id.is_some()`
/// - `ToInbox`: clears `section_id`, `snoozed_until` and `finished_at` (an inbox item
///   is not finished), preserving the rest of the reading history
///
/// # Errors
///
/// Returns `TransitionError::Illegal` if the event is not valid for the item's state.
/// Returns `TransitionError::MissingSection` if the event requires a section but none exists.
pub fn apply(
    item: &mut Item,
    event: ItemEvent,
    now: OffsetDateTime,
) -> Result<(), TransitionError> {
    let next = next_state(item.state, event)?;

    // Check section requirements before applying
    match event {
        ItemEvent::Triage | ItemEvent::Reopen | ItemEvent::Unarchive
            if item.section_id.is_none() =>
        {
            return Err(TransitionError::MissingSection);
        }
        _ => {}
    }

    // Apply field updates
    item.state = next;
    item.updated_at = now;

    match event {
        ItemEvent::Triage => {
            item.snoozed_until = None;
        }
        ItemEvent::Open => {
            item.last_opened_at = Some(now);
            if item.started_at.is_none() {
                item.started_at = Some(now);
            }
        }
        ItemEvent::Complete => {
            item.finished_at = Some(now);
        }
        ItemEvent::Reopen => {
            item.finished_at = None;
            item.snoozed_until = None;
        }
        ItemEvent::ToInbox => {
            item.section_id = None;
            item.snoozed_until = None;
            item.finished_at = None;
        }
        _ => {}
    }

    Ok(())
}
