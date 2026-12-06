//! The extension's undo of a save it just made.

use std::str::FromStr;

use axum::{
    extract::{Path, State},
    Json,
};
use lestuds_core::{Clock, ItemId, SystemClock};
use lestuds_store::{CaptureGuard, StoreError};
use serde::Serialize;

use crate::{
    captures::UNDO_WINDOW,
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    state::AppState,
};

/// `POST /api/v1/captures/{id}/undo` response.
#[derive(Debug, Serialize)]
pub struct UndoResponse {
    /// The id of the item that was deleted.
    deleted: String,
}

fn refused() -> ApiError {
    ApiError::conflict(
        "undo_unavailable",
        "that capture can no longer be undone: it was already changed",
    )
}

/// `POST /api/v1/captures/{id}/undo` — delete a capture this process just created.
///
/// Deliberately narrow: the id must be a full UUID that the capture route created
/// in this process within [`UNDO_WINDOW`], and the store re-checks in one
/// transaction that the item is still untouched where the capture left it. Any
/// other item (including one that merely matches) gets the same `409`.
#[allow(clippy::unused_async)]
pub async fn undo(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<UndoResponse>, ApiError> {
    let id = ItemId::from_str(&id)
        .map_err(|_| ApiError::bad_request("invalid_item_id", "item id must be a UUID"))?;
    let now = SystemClock.now();
    let expected = state.captures.take(id, now).ok_or_else(refused)?;
    let guard = CaptureGuard {
        created_after: now - UNDO_WINDOW,
        section_id: expected.section_id,
        priority: expected.priority,
    };
    match state.store.delete_untouched_capture(id, &guard) {
        Ok(()) => {}
        Err(StoreError::UndoUnavailable) => return Err(refused()),
        Err(error) => return Err(ApiError::from_store(error)),
    }
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::Deleted).for_item(id));
    Ok(Json(UndoResponse {
        deleted: id.to_string(),
    }))
}
