//! Sync bookkeeping: change capture, the outbox and merging of remote records.
//!
//! Triggers (migration 0009) put every local write in `sync_outbox`. The host (a `CloudKit`
//! engine in Swift) reads the outbox with [`Store::sync_pending`], reports what the server
//! accepted with [`Store::sync_sent`], and hands records that arrived to
//! [`Store::sync_apply`], which merges them under the rules in [`merge`]. The FFI crates
//! forward JSON to [`Store::sync_call`], which wraps all of these.

mod apply;
pub mod merge;
mod outbox;
mod record;

pub use apply::{ApplyReport, DroppedRecord};
pub use outbox::{Ack, PendingId, SyncStatus, MAX_ATTEMPTS};
pub use record::{
    ContentPayload, ItemPayload, ProgressPayload, RecordRef, SectionPayload, SyncKind, SyncRecord,
};

use serde::{Deserialize, Serialize};

use crate::error::StoreError;
use crate::Store;

/// One call of the JSON contract, tagged by `call`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum SyncRequest {
    /// Counts and timestamps.
    Status,
    /// Switch sync on and queue every existing row.
    Enable,
    /// Switch sync off and forget all sync bookkeeping.
    Disable,
    /// The next records to send, with payloads. `limit` defaults to 100, at most 500.
    Pending {
        /// The most records to return.
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Everything waiting to be sent, without payloads.
    PendingIds,
    /// The server accepted these records.
    Sent {
        /// One acknowledgement per record.
        acks: Vec<Ack>,
    },
    /// Records arrived from the server.
    Apply {
        /// The records to merge in.
        records: Vec<SyncRecord>,
    },
    /// The server permanently refused a record.
    Failed {
        /// The record kind.
        kind: SyncKind,
        /// The record id.
        id: String,
    },
    /// Read the saved sync-engine state.
    LoadState,
    /// Save the sync-engine state; `null` clears it.
    SaveState {
        /// The serialized state.
        #[serde(default)]
        state: Option<String>,
    },
    /// Forget what the server knows and queue everything again.
    Reset,
}

/// The answer to a [`SyncRequest`], tagged by `result`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum SyncResponse {
    /// Answer to `status`.
    Status(SyncStatus),
    /// The call succeeded and has nothing to return.
    Ok,
    /// Answer to `pending`.
    Pending {
        /// The records to send.
        records: Vec<SyncRecord>,
    },
    /// Answer to `pending_ids`.
    PendingIds {
        /// Everything waiting to be sent.
        ids: Vec<PendingId>,
    },
    /// Answer to `apply`.
    Applied(ApplyReport),
    /// Answer to `load_state`.
    State {
        /// The saved state, or null.
        state: Option<String>,
    },
}

impl Store {
    /// Run one JSON-contract call. Everything runs synchronously on the store's own
    /// connections. The FFI crates are thin wrappers around this.
    ///
    /// # Errors
    ///
    /// Returns the error of the underlying typed method.
    pub fn sync_call(&self, request: SyncRequest) -> Result<SyncResponse, StoreError> {
        Ok(match request {
            SyncRequest::Status => SyncResponse::Status(self.sync_status()?),
            SyncRequest::Enable => {
                self.sync_enable()?;
                SyncResponse::Ok
            }
            SyncRequest::Disable => {
                self.sync_disable()?;
                SyncResponse::Ok
            }
            SyncRequest::Pending { limit } => SyncResponse::Pending {
                records: self.sync_pending(limit)?,
            },
            SyncRequest::PendingIds => SyncResponse::PendingIds {
                ids: self.sync_pending_ids()?,
            },
            SyncRequest::Sent { acks } => {
                self.sync_sent(&acks)?;
                SyncResponse::Ok
            }
            SyncRequest::Apply { records } => SyncResponse::Applied(self.sync_apply(&records)?),
            SyncRequest::Failed { kind, id } => {
                self.sync_failed(kind, &id)?;
                SyncResponse::Ok
            }
            SyncRequest::LoadState => SyncResponse::State {
                state: self.sync_load_state()?,
            },
            SyncRequest::SaveState { state } => {
                self.sync_save_state(state.as_deref())?;
                SyncResponse::Ok
            }
            SyncRequest::Reset => {
                self.sync_reset()?;
                SyncResponse::Ok
            }
        })
    }
}

#[cfg(test)]
mod trigger_tests;
