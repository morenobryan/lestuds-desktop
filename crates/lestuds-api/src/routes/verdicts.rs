//! Audit verdict routes: submit findings, list them and decide on them.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use lestuds_core::{Clock, ItemId, SystemClock};
use lestuds_store::{NewVerdict, VerdictAction, VerdictGrade, VerdictStatus};
use serde::Deserialize;

use crate::{
    dto::{
        verdict_dto, AcceptVerdictRequest, AcceptedVerdict, SubmitAuditRequest,
        VerdictBatchResponse, VerdictDto,
    },
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    extract::{ApiJson, ApiQuery},
    routes::{parse_section_id, parse_verdict_id},
    state::AppState,
};

/// Query parameters accepted by `GET /api/v1/verdicts`.
#[derive(Debug, Default, Deserialize)]
pub struct VerdictQuery {
    status: Option<String>,
    section: Option<String>,
}

/// `GET /api/v1/verdicts` — verdicts newest first, optionally filtered.
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<VerdictQuery>,
) -> Result<Json<Vec<VerdictDto>>, ApiError> {
    let status = query.status.as_deref().map(parse_status).transpose()?;
    let section = query.section.as_deref().map(parse_section_id).transpose()?;
    let verdicts = state
        .blocking(move |store| {
            store
                .list_verdicts(status, section)
                .map_err(ApiError::from_store)
        })
        .await??;
    Ok(Json(verdicts.into_iter().map(verdict_dto).collect()))
}

/// `POST /api/v1/audits` — record an audit batch against a running audit run.
pub async fn submit(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<SubmitAuditRequest>,
) -> Result<(StatusCode, Json<VerdictBatchResponse>), ApiError> {
    let run_id = crate::routes::parse_run_id(&request.run_id)?;
    let run = state
        .blocking(move |store| {
            store
                .get_run(run_id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "run not found"))
        })
        .await??;
    let verdicts = request
        .verdicts
        .into_iter()
        .map(build_verdict)
        .collect::<Result<Vec<_>, _>>()?;
    let recorded = state
        .blocking(move |store| {
            store
                .insert_verdicts(run_id, &verdicts, SystemClock.now())
                .map_err(ApiError::from_store)
        })
        .await??;
    // Target the review event with the run's section, never a request value:
    // the payload has no section and the store has already checked every item
    // belongs to this run's section.
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::ReviewProposed).for_section(run.section_id));
    Ok((
        StatusCode::CREATED,
        Json(VerdictBatchResponse {
            items: recorded.into_iter().map(verdict_dto).collect(),
        }),
    ))
}

/// `POST /api/v1/verdicts/{id}/accept` — apply the proposed action.
///
/// The body is optional: an absent body means `confirm = false`. Delete verdicts
/// still require `{"confirm": true}`; the store enforces that rule.
pub async fn accept(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<ApiJson<AcceptVerdictRequest>>,
) -> Result<Json<AcceptedVerdict>, ApiError> {
    let id = parse_verdict_id(&id)?;
    let confirm = body.is_some_and(|ApiJson(request)| request.confirm);
    let (verdict, section, replacement) = state
        .blocking(move |store| {
            let verdict = store
                .get_verdict(id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "verdict not found"))?;
            // Best effort: a missing item or section must not turn an otherwise valid
            // decision into a 500 just because the refresh event cannot be targeted.
            let section = store
                .get_item(verdict.item_id)
                .ok()
                .flatten()
                .and_then(|item| item.section_id);
            let replacement = store
                .accept_verdict(id, confirm, SystemClock.now())
                .map_err(ApiError::from_store)?;
            Ok::<_, ApiError>((verdict, section, replacement))
        })
        .await??;

    let mut event = ChangeEvent::new(ChangeKind::ReviewDecided).for_item(verdict.item_id);
    if let Some(section) = section {
        event = event.for_section(section);
    }
    let _ = state.events.send(event);
    Ok(Json(AcceptedVerdict {
        item_id: replacement,
    }))
}

/// `POST /api/v1/verdicts/{id}/dismiss` — acknowledge without applying the action.
pub async fn dismiss(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_verdict_id(&id)?;
    let (verdict, section) = state
        .blocking(move |store| {
            let verdict = store
                .get_verdict(id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "verdict not found"))?;
            let section = store
                .get_item(verdict.item_id)
                .ok()
                .flatten()
                .and_then(|item| item.section_id);
            store.dismiss_verdict(id).map_err(ApiError::from_store)?;
            Ok::<_, ApiError>((verdict, section))
        })
        .await??;

    let mut event = ChangeEvent::new(ChangeKind::ReviewDecided).for_item(verdict.item_id);
    if let Some(section) = section {
        event = event.for_section(section);
    }
    let _ = state.events.send(event);
    Ok(StatusCode::NO_CONTENT)
}

/// Parse one untrusted verdict payload into the store's input type.
fn build_verdict(input: crate::dto::VerdictInput) -> Result<NewVerdict, ApiError> {
    let item_id = input
        .item_id
        .parse::<ItemId>()
        .map_err(|_| ApiError::bad_request("invalid_item_id", "item id must be a UUID"))?;
    Ok(NewVerdict {
        item_id,
        grade: parse_grade(&input.grade)?,
        reason: input.reason,
        replacement_url: input.replacement_url,
        proposed_action: parse_action(&input.proposed_action)?,
    })
}

/// Parse a verdict grade.
fn parse_grade(input: &str) -> Result<VerdictGrade, ApiError> {
    match input {
        "fresh" => Ok(VerdictGrade::Fresh),
        "dated" => Ok(VerdictGrade::Dated),
        "superseded" => Ok(VerdictGrade::Superseded),
        "broken" => Ok(VerdictGrade::Broken),
        _ => Err(ApiError::bad_request(
            "invalid_grade",
            format!("unknown verdict grade {input:?}"),
        )),
    }
}

/// Parse a proposed action.
fn parse_action(input: &str) -> Result<VerdictAction, ApiError> {
    match input {
        "none" => Ok(VerdictAction::None),
        "archive" => Ok(VerdictAction::Archive),
        "delete" => Ok(VerdictAction::Delete),
        "replace" => Ok(VerdictAction::Replace),
        _ => Err(ApiError::bad_request(
            "invalid_action",
            format!("unknown verdict action {input:?}"),
        )),
    }
}

/// Parse a verdict status filter.
fn parse_status(input: &str) -> Result<VerdictStatus, ApiError> {
    match input {
        "pending" => Ok(VerdictStatus::Pending),
        "accepted" => Ok(VerdictStatus::Accepted),
        "dismissed" => Ok(VerdictStatus::Dismissed),
        _ => Err(ApiError::bad_request(
            "invalid_status",
            format!("unknown verdict status {input:?}"),
        )),
    }
}
