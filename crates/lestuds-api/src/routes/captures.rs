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
    captures::{DefaultLaneChange, UNDO_WINDOW},
    config_store::update_config,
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
pub async fn undo(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<UndoResponse>, ApiError> {
    let id = ItemId::from_str(&id)
        .map_err(|_| ApiError::bad_request("invalid_item_id", "item id must be a UUID"))?;
    let now = SystemClock.now();
    let record = state.captures.take(id, now).ok_or_else(refused)?;
    let guard = CaptureGuard {
        created_after: now - UNDO_WINDOW,
        section_id: record.section_id,
        priority: record.priority,
        title: record.title.clone(),
        est_minutes: record.est_minutes,
    };
    let deleted = state
        .blocking(move |store| store.delete_untouched_capture(id, &guard))
        .await?;
    match deleted {
        Ok(()) => {}
        // A missing item (deleted in the app since) is the same refusal as any
        // other: the route never says whether an id exists.
        Err(StoreError::UndoUnavailable | StoreError::NotFound) => return Err(refused()),
        // Busy or I/O: nothing was decided, so keep the one attempt for a retry.
        Err(error @ (StoreError::Sqlite(_) | StoreError::Io(_))) => {
            state.captures.put_back(id, record);
            return Err(ApiError::from_store(error));
        }
        Err(error) => return Err(ApiError::from_store(error)),
    }
    // Only roll the default back when no later capture has filed into that lane:
    // a newer save relied on it, so the lane (and the default) stay.
    if let Some(change) = record
        .default_lane
        .filter(|change| state.captures.is_latest_in_lane(id, change.set))
    {
        roll_back_default_lane(&state, change).await;
    }
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::Deleted).for_item(id));
    Ok(Json(UndoResponse {
        deleted: id.to_string(),
    }))
}

/// Put the remembered default lane back, but only if it is still what this
/// capture set: a lane the user has since chosen is left alone. The lane itself
/// is never deleted on undo, so the default does not dangle either way.
async fn roll_back_default_lane(state: &AppState, change: DefaultLaneChange) {
    // Best effort, like the write that is being undone.
    let _ = update_config(&state.home, &state.config, &state.config_lock, |config| {
        if config.default_section_id == Some(change.set) {
            config.default_section_id = change.previous;
        }
    })
    .await;
}
