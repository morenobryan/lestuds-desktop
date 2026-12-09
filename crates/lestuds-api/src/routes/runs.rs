//! Freshness run routes: create (trigger), list, read and finish.
//!
//! `POST /runs` and the section trigger aliases resolve the configured command,
//! create a running run and hand execution to [`crate::commands`]. The response
//! is the freshly created running run; completion is observed through
//! `GET /runs/{id}` or `POST /runs/{id}/finish`.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use lestuds_core::{Clock, SystemClock};
use lestuds_store::{RunKind, RunStatus};
use serde::Deserialize;

use crate::{
    dto::{CreateRunRequest, FinishRunRequest, RunDto},
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    extract::{ApiJson, ApiQuery},
    routes::{parse_run_id, parse_section_id},
    state::AppState,
};

/// Query parameters accepted by `GET /api/v1/runs`.
#[derive(Debug, Default, Deserialize)]
pub struct RunQuery {
    kind: Option<String>,
    section: Option<String>,
}

/// Query parameters accepted by `GET /api/v1/audits`.
#[derive(Debug, Default, Deserialize)]
pub struct AuditQuery {
    section: Option<String>,
}

/// `GET /api/v1/runs` — runs newest first, optionally filtered by kind and section.
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<RunQuery>,
) -> Result<Json<Vec<RunDto>>, ApiError> {
    let kind = query.kind.as_deref().map(parse_kind).transpose()?;
    let section = query.section.as_deref().map(parse_section_id).transpose()?;
    Ok(Json(list_runs(&state, kind, section).await?))
}

/// `GET /api/v1/audits` — the audit-run alias of `GET /runs?kind=audit`.
pub async fn list_audits(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<AuditQuery>,
) -> Result<Json<Vec<RunDto>>, ApiError> {
    let section = query.section.as_deref().map(parse_section_id).transpose()?;
    Ok(Json(
        list_runs(&state, Some(RunKind::Audit), section).await?,
    ))
}

/// `POST /api/v1/runs` — start the configured command for a section.
pub async fn create(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<CreateRunRequest>,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    let kind = parse_kind(&request.kind)?;
    let section = parse_section_id(&request.section_id)?;
    triggered(&state, kind, section).await
}

/// `POST /api/v1/sections/{id}/refresh` — trigger a refresh run.
pub async fn trigger_refresh(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    let section = parse_section_id(&id)?;
    triggered(&state, RunKind::Refresh, section).await
}

/// `POST /api/v1/sections/{id}/audit` — trigger an audit run.
pub async fn trigger_audit(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    let section = parse_section_id(&id)?;
    triggered(&state, RunKind::Audit, section).await
}

async fn triggered(
    state: &AppState,
    kind: RunKind,
    section: lestuds_core::SectionId,
) -> Result<(StatusCode, Json<RunDto>), ApiError> {
    let run = crate::commands::trigger(state, kind, section).await?;
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::ReviewProposed).for_section(section));
    Ok((StatusCode::ACCEPTED, Json(RunDto::from(run))))
}

/// `GET /api/v1/runs/{id}` — one run.
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RunDto>, ApiError> {
    let id = parse_run_id(&id)?;
    let run = state
        .blocking(move |store| {
            store
                .get_run(id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "run not found"))
        })
        .await??;
    Ok(Json(RunDto::from(run)))
}

/// `POST /api/v1/runs/{id}/finish` — record the terminal status of a running run.
pub async fn finish(
    State(state): State<AppState>,
    Path(id): Path<String>,
    ApiJson(request): ApiJson<FinishRunRequest>,
) -> Result<Json<RunDto>, ApiError> {
    let id = parse_run_id(&id)?;
    let status = parse_finish_status(&request.status)?;
    let token = state.token.read().await.expose().to_string();
    let log_excerpt = request
        .log_excerpt
        .as_deref()
        .map(|log| crate::commands::redact_secret(log, &token));
    let proposal_count = request.proposal_count;
    let run = state
        .blocking(move |store| {
            store
                .finish_run(
                    id,
                    status,
                    log_excerpt.as_deref(),
                    proposal_count,
                    SystemClock.now(),
                )
                .map_err(ApiError::from_store)
        })
        .await??;
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::ReviewProposed).for_section(run.section_id));
    Ok(Json(RunDto::from(run)))
}

/// Read and convert runs with an already-validated filter.
async fn list_runs(
    state: &AppState,
    kind: Option<RunKind>,
    section: Option<lestuds_core::SectionId>,
) -> Result<Vec<RunDto>, ApiError> {
    state
        .blocking(move |store| {
            store
                .list_runs(kind, section)
                .map_err(ApiError::from_store)
                .map(|runs| runs.into_iter().map(RunDto::from).collect())
        })
        .await?
}

/// Parse the `kind` query value or the create body's kind.
fn parse_kind(input: &str) -> Result<RunKind, ApiError> {
    match input {
        "refresh" => Ok(RunKind::Refresh),
        "audit" => Ok(RunKind::Audit),
        _ => Err(ApiError::bad_request(
            "invalid_run_kind",
            format!("unknown run kind {input:?}"),
        )),
    }
}

/// Parse a terminal status; `running` is rejected by the contract and the store.
fn parse_finish_status(input: &str) -> Result<RunStatus, ApiError> {
    match input {
        "finished" => Ok(RunStatus::Finished),
        "failed" => Ok(RunStatus::Failed),
        _ => Err(ApiError::bad_request(
            "invalid_run_status",
            format!("a run cannot finish as {input:?}"),
        )),
    }
}
