//! Section listing and creation.

use axum::{extract::State, http::StatusCode, Json};
use lestuds_core::{Section, SectionKind, UuidGen};

use crate::{
    dto::CreateSectionRequest,
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    extract::ApiJson,
    state::AppState,
};

/// `GET /api/v1/sections` — every non-archived section in display order.
#[allow(clippy::unused_async)]
pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<Section>>, ApiError> {
    let sections = state.store.list_sections().map_err(ApiError::from_store)?;
    Ok(Json(sections))
}

/// `POST /api/v1/sections` — create a section, defaulting to evergreen.
#[allow(clippy::unused_async)]
pub async fn create(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<CreateSectionRequest>,
) -> Result<(StatusCode, Json<Section>), ApiError> {
    let kind = request.kind.unwrap_or(SectionKind::Evergreen);
    let ids = UuidGen;
    let section = state
        .store
        .insert_section_with_kind(&request.name, kind, &ids)
        .map_err(ApiError::from_store)?;

    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::SectionCreated).for_section(section.id));
    Ok((StatusCode::CREATED, Json(section)))
}
