//! Study actions over HTTP: partial metadata edits and lifecycle transitions.
//!
//! Every handler resolves the path id (full UUID or unambiguous prefix), delegates
//! the write to a narrow store method, and broadcasts a change event only after the
//! transaction commits. State, snooze and progress writes have dedicated routes so
//! the core rules stay authoritative; `PATCH` cannot reach them.

use std::str::FromStr;

use axum::{
    extract::{Path, State},
    Json,
};
use lestuds_core::{Clock, Item, ItemId, Section, SectionId, SystemClock, UuidGen};
use lestuds_store::{MetadataPatch, Store};
use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{
    config_store::update_config,
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    extract::ApiJson,
    state::AppState,
};

/// `PATCH /api/v1/items/{id}` body.
///
/// `serde`'s double option distinguishes an absent field (unchanged) from an
/// explicit `null` (clear) for the nullable columns. Unknown fields — notably
/// `state` and `snoozed_until` — are rejected by the extractor.
#[allow(
    clippy::option_option,
    reason = "PATCH distinguishes an absent field from an explicit null"
)]
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    /// Replacement title; `null` is rejected rather than clearing the title.
    #[serde(default, deserialize_with = "double_option")]
    title: Option<Option<String>>,
    /// Replacement priority multiplier; `null` is rejected.
    #[serde(default, deserialize_with = "double_option")]
    priority: Option<Option<f64>>,
    /// Replacement estimate; `null` clears it.
    #[serde(default, deserialize_with = "double_option")]
    est_minutes: Option<Option<u32>>,
    /// Replacement notes; `null` clears them.
    #[serde(default, deserialize_with = "double_option")]
    notes: Option<Option<String>>,
}

/// Deserialize `Option<T>` while still recording that the field was present.
///
/// Combined with `#[serde(default)]`, this yields `None` for an absent field,
/// `Some(None)` for an explicit `null`, and `Some(Some(value))` otherwise.
#[allow(
    clippy::option_option,
    reason = "PATCH distinguishes an absent field from an explicit null"
)]
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// `POST /api/v1/items/{id}/triage` body. Exactly one section selector is required.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriageRequest {
    /// Existing non-archived section by id.
    #[serde(default)]
    section_id: Option<String>,
    /// Section by name, created at the end when it does not exist yet.
    #[serde(default)]
    section_name: Option<String>,
    /// Optional estimate applied while triaging.
    #[serde(default)]
    est_minutes: Option<u32>,
}

/// `POST /api/v1/items/{id}/triage` response: the item plus the stored section.
///
/// The section is flattened beside the item fields so existing clients that read
/// the item shape keep working, while the CLI can print the server-resolved lane
/// name (which may differ from the requested spelling).
#[derive(Debug, Serialize)]
pub struct TriageResponse {
    /// The updated item.
    #[serde(flatten)]
    item: Item,
    /// The existing or newly created section, with its canonical name.
    section: Section,
}

/// `POST /api/v1/items/{id}/snooze` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnoozeRequest {
    /// RFC 3339 instant; the store applies the core rule and stores it as given.
    until: String,
}

/// `POST /api/v1/items/{id}/progress` body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgressRequest {
    /// Finite fraction in `[0, 1]`; out-of-range values are rejected here.
    fraction: f64,
}

/// `PATCH /api/v1/items/{id}` — partial metadata update.
pub async fn patch(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<UpdateRequest>,
) -> Result<Json<Item>, ApiError> {
    let id = resolve(&state, id).await?;

    let title = match request.title {
        None => None,
        Some(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(ApiError::bad_request(
                    "invalid_title",
                    "title must not be blank",
                ));
            }
            Some(trimmed.to_string())
        }
        Some(None) => {
            return Err(ApiError::bad_request(
                "invalid_title",
                "title must not be blank",
            ));
        }
    };
    let priority = match request.priority {
        None => None,
        Some(Some(priority)) if priority.is_finite() => Some(priority),
        Some(Some(_) | None) => {
            return Err(ApiError::bad_request(
                "invalid_priority",
                "priority must be a finite number",
            ));
        }
    };

    let patch = MetadataPatch {
        title,
        priority,
        est_minutes: request.est_minutes,
        notes: request.notes,
    };
    // An empty patch is a read: no IMMEDIATE transaction and no change event.
    if patch.is_empty() {
        let item = state.blocking(move |store| load_item(store, id)).await??;
        return Ok(Json(item));
    }

    let item = state
        .blocking(move |store| {
            store
                .update_metadata(id, &patch, SystemClock.now())
                .map_err(ApiError::from_store)
        })
        .await??;
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::MetadataUpdated).for_item(item.id));
    Ok(Json(item))
}

/// `POST /api/v1/items/{id}/triage` — file an inbox item at a lane's tail.
pub async fn triage(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<TriageRequest>,
) -> Result<Json<TriageResponse>, ApiError> {
    let section_name = match (
        request.section_id.as_deref(),
        request.section_name.as_deref(),
    ) {
        (Some(_), Some(_)) | (None, None) => {
            return Err(ApiError::bad_request(
                "invalid_section",
                "supply exactly one of section_id or section_name",
            ));
        }
        (Some(raw), None) => {
            let section_id = SectionId::from_str(raw).map_err(|_| {
                ApiError::bad_request("invalid_section", "section id must be a UUID")
            })?;
            state
                .blocking(move |store| {
                    store
                        .get_section(section_id)
                        .map_err(ApiError::from_store)?
                        .ok_or_else(|| ApiError::not_found("not_found", "section not found"))
                })
                .await??
                .name
        }
        (None, Some(name)) => name.to_string(),
    };

    let est_minutes = request.est_minutes;
    let (item, item_id, section) = state
        .blocking(move |store| {
            let id = store.resolve_item_id(&id).map_err(ApiError::from_store)?;
            let ids = UuidGen;
            let (item_id, section) = store
                .triage_item(
                    &id.to_string(),
                    &section_name,
                    est_minutes,
                    &ids,
                    SystemClock.now(),
                )
                .map_err(ApiError::from_store)?;
            let item = load_item(store, item_id)?;
            Ok::<_, ApiError>((item, item_id, section))
        })
        .await??;
    // Best effort: the triage already succeeded, so a config write failure must
    // not turn it into an error. The shared lock preserves concurrent settings.
    let _ = update_config(&state.home, &state.config, &state.config_lock, |config| {
        config.default_section_id = Some(section.id);
    })
    .await;

    let _ = state.events.send(
        ChangeEvent::new(ChangeKind::Triaged)
            .for_item(item_id)
            .for_section(section.id),
    );
    Ok(Json(TriageResponse { item, section }))
}

/// `POST /api/v1/items/{id}/complete` — mark a queued or reading item done.
pub async fn complete(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Item>, ApiError> {
    let (id, item) = state
        .blocking(move |store| {
            let id = store.resolve_item_id(&id).map_err(ApiError::from_store)?;
            store
                .complete_item(id, SystemClock.now())
                .map_err(ApiError::from_store)?;
            Ok::<_, ApiError>((id, load_item(store, id)?))
        })
        .await??;

    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::Completed).for_item(id));
    Ok(Json(item))
}

/// `POST /api/v1/items/{id}/snooze` — apply the core snooze rule.
pub async fn snooze(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<SnoozeRequest>,
) -> Result<Json<Item>, ApiError> {
    let until = OffsetDateTime::parse(&request.until, &Rfc3339)
        .map_err(|_| ApiError::bad_request("invalid_until", "until must be RFC 3339"))?;
    let (id, item) = state
        .blocking(move |store| {
            let id = store.resolve_item_id(&id).map_err(ApiError::from_store)?;
            store
                .snooze_item(id, until, SystemClock.now())
                .map_err(ApiError::from_store)?;
            Ok::<_, ApiError>((id, load_item(store, id)?))
        })
        .await??;

    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::Snoozed).for_item(id));
    Ok(Json(item))
}

/// `POST /api/v1/items/{id}/progress` — persist reading progress.
pub async fn progress(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<ProgressRequest>,
) -> Result<Json<Item>, ApiError> {
    // The store clamps for internal callers; the HTTP contract is stricter and
    // rejects anything outside the documented inclusive range.
    if !request.fraction.is_finite() || !(0.0..=1.0).contains(&request.fraction) {
        return Err(ApiError::bad_request(
            "invalid_progress",
            "reading progress must be a finite fraction between 0 and 1",
        ));
    }
    let fraction = request.fraction;
    let (id, item) = state
        .blocking(move |store| {
            let id = store.resolve_item_id(&id).map_err(ApiError::from_store)?;
            store
                .set_progress(id, fraction, SystemClock.now())
                .map_err(ApiError::from_store)?;
            Ok::<_, ApiError>((id, load_item(store, id)?))
        })
        .await??;

    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::Progressed).for_item(id));
    Ok(Json(item))
}

/// Resolve a path id (full UUID or unambiguous prefix) off the runtime thread.
async fn resolve(state: &AppState, raw: String) -> Result<ItemId, ApiError> {
    state
        .blocking(move |store| store.resolve_item_id(&raw).map_err(ApiError::from_store))
        .await?
}

/// Read back the item a successful action just wrote.
fn load_item(store: &Store, id: ItemId) -> Result<Item, ApiError> {
    store
        .get_item(id)
        .map_err(ApiError::from_store)?
        .ok_or_else(|| ApiError::internal("internal", "updated item disappeared"))
}
