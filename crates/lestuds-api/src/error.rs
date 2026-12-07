//! HTTP error payloads shared by every route.

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use lestuds_core::ItemError;
use lestuds_store::StoreError;
use serde::Serialize;

/// The JSON error envelope: `{"error":{"code","message","details"?}}`.
#[derive(Debug, Serialize)]
struct ErrorEnvelope {
    error: ErrorPayload,
}

#[derive(Debug, Serialize)]
struct ErrorPayload {
    code: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<serde_json::Value>,
}

/// An API error with a stable code, HTTP status, message and optional details.
#[derive(Debug, Clone)]
pub struct ApiError {
    status: StatusCode,
    code: String,
    message: String,
    details: Option<Box<serde_json::Value>>,
}

impl ApiError {
    /// Build an error with `status`, a stable `code` and a human-readable `message`.
    #[must_use]
    pub fn new(status: StatusCode, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    /// Attach structured details, such as the existing item id for a duplicate.
    #[must_use]
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(Box::new(details));
        self
    }

    /// A `400 Bad Request` with the given code.
    #[must_use]
    pub fn bad_request(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    /// A `401 Unauthorized` with the given code.
    #[must_use]
    pub fn unauthorized(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, code, message)
    }

    /// A `403 Forbidden` with the given code.
    #[must_use]
    pub fn forbidden(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, message)
    }

    /// A `404 Not Found` with the given code.
    #[must_use]
    pub fn not_found(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, message)
    }

    /// A `409 Conflict` with the given code.
    #[must_use]
    pub fn conflict(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }

    /// A `410 Gone` with the given code.
    #[must_use]
    pub fn gone(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::GONE, code, message)
    }

    /// A `429 Too Many Requests` with the given code.
    #[must_use]
    pub fn too_many_requests(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::TOO_MANY_REQUESTS, code, message)
    }

    /// A `500 Internal Server Error` with the given code.
    #[must_use]
    pub fn internal(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, code, message)
    }

    /// A `503 Service Unavailable` with the given code.
    #[must_use]
    pub fn unavailable(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, code, message)
    }

    /// Map a store failure to the stable HTTP contract.
    ///
    /// Validation failures are `400`, missing rows `404`, state and duplicate
    /// conflicts `409`, and anything unrecognised `500` without leaking internals.
    // The mapping is deliberately one flat table of arms per store error so a
    // new error cannot be added without deciding its status code here.
    #[allow(clippy::too_many_lines)]
    #[must_use]
    pub fn from_store(error: StoreError) -> Self {
        match error {
            StoreError::InvalidUrl(detail) => Self::bad_request("invalid_url", detail),
            StoreError::InvalidSectionName => {
                Self::bad_request("invalid_section_name", "section name cannot be empty")
            }
            StoreError::InvalidColour => {
                Self::bad_request("invalid_colour", "lane colour must be between 0 and 7")
            }
            StoreError::InvalidCursor => Self::bad_request("invalid_cursor", "invalid cursor"),
            StoreError::InvalidProgress => {
                Self::bad_request("invalid_progress", "reading progress must be finite")
            }
            StoreError::InvalidPriority => {
                Self::bad_request("invalid_priority", "priority must be finite")
            }
            StoreError::InvalidPages => Self::bad_request(
                "invalid_pages",
                "total pages must be positive and the page must not exceed it",
            ),
            StoreError::EmptyBatch => {
                Self::bad_request("empty_batch", "no items were supplied for batch triage")
            }
            StoreError::PagesNotAllowed(state) => Self::conflict(
                "pages_not_allowed",
                format!("cannot set pages for an item in the {state:?} state"),
            ),
            StoreError::InvalidPositionHint => Self::bad_request(
                "invalid_position_hint",
                "position hint is empty, oversized, or contains control text",
            ),
            StoreError::PositionHintNotAllowed(state) => Self::conflict(
                "position_hint_not_allowed",
                format!("cannot set a position hint for an item in the {state:?} state"),
            ),
            StoreError::NotesNotAllowed(state) => Self::conflict(
                "notes_not_allowed",
                format!("cannot set notes for an item in the {state:?} state"),
            ),
            StoreError::ReorderNotAllowed(state) => Self::conflict(
                "reorder_not_allowed",
                format!("cannot reorder an item in the {state:?} state"),
            ),
            StoreError::RefileNotAllowed(state) => Self::conflict(
                "refile_not_allowed",
                format!("cannot move an item in the {state:?} state to another lane"),
            ),
            StoreError::MediumNeedsUrl => Self::bad_request(
                "medium_needs_url",
                "an item without a URL cannot be an article, paper or video",
            ),
            StoreError::AmbiguousItemId => Self::bad_request(
                "ambiguous_item_id",
                "item id prefix matches more than one item",
            ),
            StoreError::NotFound => Self::not_found("not_found", "not found"),
            StoreError::InvalidItemId => Self::not_found("invalid_item_id", "invalid item id"),
            StoreError::DuplicateSection => Self::conflict(
                "duplicate_section",
                "a section with this name already exists",
            ),
            StoreError::DuplicateFocus => {
                Self::conflict("duplicate_focus", "a focus section already exists")
            }
            StoreError::DuplicateUrl => {
                Self::conflict("duplicate", "an item with this URL already exists")
            }
            StoreError::Transition(error) => Self::conflict("conflict", error.to_string()),
            StoreError::UndoUnavailable => Self::conflict(
                "undo_unavailable",
                "the item changed since that action, so it cannot be undone",
            ),
            StoreError::SnoozeNotAllowed(state) => Self::conflict(
                "snooze_not_allowed",
                format!("cannot snooze an item in the {state:?} state"),
            ),
            StoreError::OpenNotAllowed(state) => Self::bad_request(
                "invalid_state",
                format!("cannot open an item in the {state:?} state"),
            ),
            StoreError::ProgressNotAllowed(state) => Self::conflict(
                "progress_not_allowed",
                format!("cannot save progress for an item in the {state:?} state"),
            ),
            StoreError::PriorityExhausted => {
                Self::conflict("conflict", "could not allocate a queued priority")
            }
            StoreError::InvalidSection => {
                Self::not_found("section_not_found", "section does not exist")
            }
            StoreError::InvalidRunStatus(status) => Self::bad_request(
                "invalid_run_status",
                format!("a run cannot finish as {status:?}"),
            ),
            StoreError::SuggestionCap(cap) => Self::conflict(
                "suggestion_cap",
                format!("the suggestion cap of {cap} has been reached"),
            ),
            StoreError::AuditCap(cap) => Self::conflict(
                "audit_cap",
                format!("the audit cap of {cap} has been reached"),
            ),
            StoreError::WrongRunKind => {
                Self::conflict("wrong_run_kind", "wrong run kind for this operation")
            }
            StoreError::RunNotRunning => Self::conflict("run_not_running", "run is not running"),
            StoreError::RunAlreadyRunning => {
                Self::conflict("already_running", "a run of this kind is already running")
            }
            StoreError::InvalidSuggestion(detail) => {
                Self::bad_request("invalid_suggestion", detail)
            }
            StoreError::InvalidVerdict(detail) => Self::bad_request("invalid_verdict", detail),
            StoreError::SuggestionNotPending => {
                Self::conflict("suggestion_not_pending", "suggestion is not pending")
            }
            StoreError::VerdictNotPending => {
                Self::conflict("verdict_not_pending", "verdict is not pending")
            }
            StoreError::VerdictSectionMismatch => Self::conflict(
                "verdict_section_mismatch",
                "verdict item does not belong to the run's section",
            ),
            StoreError::DeleteConfirmationRequired => Self::conflict(
                "confirmation_required",
                "deleting an item requires explicit confirmation",
            ),
            StoreError::ExtractionSourceChanged
            | StoreError::ExtractionJobCancelled
            | StoreError::Invariant(_)
            | StoreError::InvalidBackupPath(_)
            | StoreError::BackupVerification(_)
            | StoreError::HardLinksUnsupported(_)
            | StoreError::ExportExists(_)
            | StoreError::ExportDirectoryNotEmpty(_)
            | StoreError::ExportNotDirectory(_)
            | StoreError::Export(_)
            | StoreError::Sqlite(_)
            | StoreError::Io(_)
            | StoreError::Migration(_) => {
                Self::internal("internal", "the request could not be completed")
            }
        }
    }

    /// Map a core item-construction failure to `400 invalid_item`.
    #[must_use]
    pub fn from_item(error: &ItemError) -> Self {
        match error {
            ItemError::UrlRequired => {
                Self::bad_request("invalid_item", "a URL is required for this medium")
            }
            ItemError::EmptyTitle => Self::bad_request("invalid_item", "title must not be blank"),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorEnvelope {
            error: ErrorPayload {
                code: self.code,
                message: self.message,
                details: self.details.map(|details| *details),
            },
        };
        (self.status, Json(body)).into_response()
    }
}
