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

/// The remembered default lane before and after a capture changed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultLaneChange {
    /// The default lane before the capture (`None` when there was none).
    pub previous: Option<SectionId>,
    /// The lane the capture set as the default.
    pub set: SectionId,
}

/// What a capture left behind, which the undo compares against and rolls back.
#[derive(Debug, Clone)]
pub struct CaptureRecord {
    at: OffsetDateTime,
    /// The lane the capture filed into; `None` means the inbox.
    pub section_id: Option<SectionId>,
    /// The priority the insert gave it.
    pub priority: f64,
    /// The title the capture stored.
    pub title: String,
    /// The estimate the capture stored.
    pub est_minutes: Option<u32>,
    /// The remembered default lane change this capture made, if any.
    pub default_lane: Option<DefaultLaneChange>,
}

impl CaptureRecord {
    /// A record for a capture made at `at`, with no side effects noted yet.
    #[must_use]
    pub const fn new(
        at: OffsetDateTime,
        section_id: Option<SectionId>,
        priority: f64,
        title: String,
        est_minutes: Option<u32>,
    ) -> Self {
        Self {
            at,
            section_id,
            priority,
            title,
            est_minutes,
            default_lane: None,
        }
    }
}

/// Captures created by this process that may still be undone.
#[derive(Debug, Clone, Default)]
pub struct CaptureLedger {
    entries: Arc<Mutex<HashMap<ItemId, CaptureRecord>>>,
    /// The most recent capture filed into each lane. It outlives the entry
    /// itself, so a lane another capture has used since is never rolled back.
    latest_by_lane: Arc<Mutex<HashMap<SectionId, ItemId>>>,
}

impl CaptureLedger {
    /// Remember a capture that just created `id`.
    pub fn record(&self, id: ItemId, record: CaptureRecord) {
        let now = record.at;
        if let Some(lane) = record.section_id {
            self.latest_by_lane
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(lane, id);
        }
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
        entries.insert(id, record);
    }

    /// Take the record for `id`, if it is still inside the window. An undo gets
    /// one attempt: the record is gone whether or not the delete then succeeds,
    /// unless the caller [`put_back`](Self::put_back)s it after a transient error.
    pub fn take(&self, id: ItemId, now: OffsetDateTime) -> Option<CaptureRecord> {
        let record = self
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id)?;
        (now - record.at <= UNDO_WINDOW).then_some(record)
    }

    /// Whether `id` is the most recent capture filed into `lane`, so no other
    /// capture has relied on that lane (or the default it set) since.
    pub fn is_latest_in_lane(&self, id: ItemId, lane: SectionId) -> bool {
        self.latest_by_lane
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&lane)
            == Some(&id)
    }

    /// Return a record taken for an attempt that failed transiently (the store
    /// was busy), so the user can retry. A refusal must not call this.
    pub fn put_back(&self, id: ItemId, record: CaptureRecord) {
        self.entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_capture_into_a_lane_is_latest() {
        let ledger = CaptureLedger::default();
        let lane = SectionId::new();
        let (first, second) = (ItemId::new(), ItemId::new());
        let now = OffsetDateTime::UNIX_EPOCH;
        for id in [first, second] {
            let mut r = record(now);
            r.section_id = Some(lane);
            ledger.record(id, r);
        }
        assert!(!ledger.is_latest_in_lane(first, lane));
        assert!(ledger.is_latest_in_lane(second, lane));
    }

    fn record(at: OffsetDateTime) -> CaptureRecord {
        CaptureRecord::new(at, None, 1.0, "t".to_string(), None)
    }

    #[test]
    fn take_is_one_shot_until_put_back() {
        let ledger = CaptureLedger::default();
        let id = ItemId::new();
        let now = OffsetDateTime::UNIX_EPOCH;
        ledger.record(id, record(now));
        let taken = ledger.take(id, now).expect("first take");
        assert!(ledger.take(id, now).is_none(), "consumed");
        ledger.put_back(id, taken);
        assert!(
            ledger.take(id, now).is_some(),
            "retry after a transient error"
        );
    }

    #[test]
    fn an_expired_record_is_not_returned() {
        let ledger = CaptureLedger::default();
        let id = ItemId::new();
        let now = OffsetDateTime::UNIX_EPOCH;
        ledger.record(id, record(now));
        assert!(ledger
            .take(id, now + UNDO_WINDOW + Duration::seconds(1))
            .is_none());
    }
}
