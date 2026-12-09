//! Sync bookkeeping: change capture, the outbox and merging of remote records.

pub mod merge;
mod record;

pub use record::{
    ContentPayload, ItemPayload, ProgressPayload, RecordRef, SectionPayload, SyncKind, SyncRecord,
};

#[cfg(test)]
mod trigger_tests;
