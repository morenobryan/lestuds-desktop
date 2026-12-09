//! Suggestion routes: submit a refresh batch, list proposals and decide on them.
//!
//! Validation, caps and dedup stay in the store. The handler only parses the
//! transport shape, optionally opens an ad-hoc run, and turns store errors into
//! the stable HTTP envelope.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use lestuds_core::{Clock, Medium, SystemClock};
use lestuds_store::{NewSuggestion, RunId, RunKind, RunStatus, Store, SuggestionStatus};
use serde::Deserialize;

use crate::{
    dto::{
        suggestion_dto, AcceptedSuggestion, SubmitSuggestionsRequest, SuggestionBatchResponse,
        SuggestionDto,
    },
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    extract::{ApiJson, ApiQuery},
    routes::{parse_run_id, parse_section_id, parse_suggestion_id},
    state::AppState,
};

/// Query parameters accepted by `GET /api/v1/suggestions`.
#[derive(Debug, Default, Deserialize)]
pub struct SuggestionQuery {
    status: Option<String>,
    run: Option<String>,
}

/// `GET /api/v1/suggestions` — suggestions newest first, optionally filtered.
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<SuggestionQuery>,
) -> Result<Json<Vec<SuggestionDto>>, ApiError> {
    let status = query.status.as_deref().map(parse_status).transpose()?;
    let run = query.run.as_deref().map(parse_run_id).transpose()?;
    let suggestions = state
        .blocking(move |store| {
            store
                .list_suggestions(status, run)
                .map_err(ApiError::from_store)
        })
        .await??;
    Ok(Json(suggestions.into_iter().map(suggestion_dto).collect()))
}

/// `POST /api/v1/suggestions` — record a refresh batch.
///
/// With no `run_id`, an ad-hoc refresh run is created, filled and finished so a
/// command can submit one batch without a separate lifecycle call. That run is
/// running only for the duration of this request, but a concurrent trigger for
/// the same section and kind can observe `already_running` during that window.
/// If the final lifecycle update fails after the proposals were committed, the
/// error's `details` report `proposals_committed`: the proposals are stored and
/// remain pending in review; only the ad-hoc run could not be marked finished.
pub async fn submit(
    State(state): State<AppState>,
    ApiJson(request): ApiJson<SubmitSuggestionsRequest>,
) -> Result<(StatusCode, Json<SuggestionBatchResponse>), ApiError> {
    let now = SystemClock.now();
    let explicit_run = match request.run_id.as_deref() {
        Some(raw) => {
            let id = parse_run_id(raw)?;
            let run = state
                .blocking(move |store| {
                    store
                        .get_run(id)
                        .map_err(ApiError::from_store)?
                        .ok_or_else(|| ApiError::not_found("not_found", "run not found"))
                })
                .await??;
            Some(run)
        }
        None => None,
    };

    let section = match request.section_id.as_deref() {
        Some(raw) => parse_section_id(raw)?,
        None => explicit_run
            .as_ref()
            .map(|run| run.section_id)
            .ok_or_else(|| {
                ApiError::bad_request(
                    "section_required",
                    "section_id is required when no run_id is supplied",
                )
            })?,
    };

    let items = request
        .items
        .into_iter()
        .map(|input| build_suggestion(section, input))
        .collect::<Result<Vec<_>, _>>()?;

    let recorded = state
        .blocking(move |store| {
            if let Some(run) = explicit_run {
                store
                    .insert_suggestions(run.id, &items, now)
                    .map_err(ApiError::from_store)
            } else {
                // Validate before opening the ad-hoc run so a bad batch leaves no
                // phantom failed run behind. Ad-hoc clients are trusted local tooling,
                // but the store's per-section pending cap still bounds how much review
                // load they can create.
                store
                    .validate_suggestions(section, &items)
                    .map_err(ApiError::from_store)?;
                insert_ad_hoc(store, section, &items, now)
            }
        })
        .await??;

    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::ReviewProposed).for_section(section));

    Ok((
        StatusCode::CREATED,
        Json(SuggestionBatchResponse {
            items: recorded.into_iter().map(suggestion_dto).collect(),
        }),
    ))
}

/// Create a refresh run, insert the batch and immediately finish it.
///
/// The caller validates first, so ordinary payload, cap and section failures
/// never reach this point. A failure here can only come from a concurrent change
/// between validation and insert; the run is then finished as `failed` rather
/// than left `running`. If the insert succeeds but the terminal update fails,
/// the proposals are already committed and stay pending in review; the error
/// returned from [`finish_ad_hoc_run`] makes that distinction explicit.
fn insert_ad_hoc(
    store: &Store,
    section: lestuds_core::SectionId,
    items: &[NewSuggestion],
    now: time::OffsetDateTime,
) -> Result<Vec<lestuds_store::Suggestion>, ApiError> {
    let run = store
        .create_run(RunKind::Refresh, section, now)
        .map_err(ApiError::from_store)?;
    match store.insert_suggestions(run.id, items, now) {
        Ok(recorded) => {
            let count = u32::try_from(recorded.len()).unwrap_or(u32::MAX);
            finish_ad_hoc_run(store, run.id, count)?;
            Ok(recorded)
        }
        Err(error) => {
            let _ = store.finish_run(
                run.id,
                RunStatus::Failed,
                Some(&error.to_string()),
                0,
                SystemClock.now(),
            );
            Err(ApiError::from_store(error))
        }
    }
}

/// Finish the ad-hoc run, recording `failed` when the finish itself fails.
///
/// A failed terminal update must never leave the row `running` for the next
/// trigger to collide with; the second best-effort update records the failure.
/// The caller has already committed the proposals, so the returned error carries
/// `proposals_committed` in its details: the review queue keeps them even though
/// the run could not be marked finished.
fn finish_ad_hoc_run(store: &Store, run_id: RunId, count: u32) -> Result<(), ApiError> {
    let now = SystemClock.now();
    if let Err(error) = store.finish_run(run_id, RunStatus::Finished, None, count, now) {
        let _ = store.finish_run(run_id, RunStatus::Failed, Some(&error.to_string()), 0, now);
        return Err(ApiError::from_store(error).with_details(serde_json::json!({
            "run_id": run_id.to_string(),
            "proposals_committed": count,
            "detail": "the proposals were stored and remain pending in review; \
                       only the ad-hoc run could not be marked finished",
        })));
    }
    Ok(())
}

/// `POST /api/v1/suggestions/{id}/accept` — insert a queued item at the end of its estimate group.
pub async fn accept(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AcceptedSuggestion>, ApiError> {
    let id = parse_suggestion_id(&id)?;
    let (item_id, section) = state
        .blocking(move |store| {
            let item_id = store
                .accept_suggestion(id, SystemClock.now())
                .map_err(ApiError::from_store)?;
            let section = store
                .get_item(item_id)
                .ok()
                .flatten()
                .and_then(|item| item.section_id);
            Ok::<_, ApiError>((item_id, section))
        })
        .await??;

    let mut event = ChangeEvent::new(ChangeKind::ReviewDecided).for_item(item_id);
    if let Some(section) = section {
        event = event.for_section(section);
    }
    let _ = state.events.send(event);
    Ok(Json(AcceptedSuggestion { item_id }))
}

/// `POST /api/v1/suggestions/{id}/reject` — decline a pending proposal.
pub async fn reject(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_suggestion_id(&id)?;
    let suggestion = state
        .blocking(move |store| {
            let suggestion = store
                .get_suggestion(id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "suggestion not found"))?;
            store.reject_suggestion(id).map_err(ApiError::from_store)?;
            Ok::<_, ApiError>(suggestion)
        })
        .await??;
    let _ = state
        .events
        .send(ChangeEvent::new(ChangeKind::ReviewDecided).for_section(suggestion.section_id));
    Ok(StatusCode::NO_CONTENT)
}

/// Build one store input, parsing the medium with the same domain error code as
/// the rest of suggestion validation.
fn build_suggestion(
    section: lestuds_core::SectionId,
    input: crate::dto::SuggestionInput,
) -> Result<NewSuggestion, ApiError> {
    Ok(NewSuggestion {
        section_id: section,
        url: input.url,
        title: input.title,
        medium: parse_medium(&input.medium)?,
        est_minutes: input.est_minutes,
        rationale: input.rationale,
        source: input.source,
    })
}

/// Parse a suggestion medium; unknown values are `400 invalid_suggestion`.
fn parse_medium(input: &str) -> Result<Medium, ApiError> {
    match input {
        "article" => Ok(Medium::Article),
        "paper" => Ok(Medium::Paper),
        "video" => Ok(Medium::Video),
        "book" => Ok(Medium::Book),
        "project" => Ok(Medium::Project),
        "course" => Ok(Medium::Course),
        "podcast" => Ok(Medium::Podcast),
        _ => Err(ApiError::bad_request(
            "invalid_suggestion",
            format!("unknown medium {input:?}"),
        )),
    }
}

/// Parse a suggestion status filter.
fn parse_status(input: &str) -> Result<SuggestionStatus, ApiError> {
    match input {
        "pending" => Ok(SuggestionStatus::Pending),
        "accepted" => Ok(SuggestionStatus::Accepted),
        "rejected" => Ok(SuggestionStatus::Rejected),
        "duplicate" => Ok(SuggestionStatus::Duplicate),
        _ => Err(ApiError::bad_request(
            "invalid_status",
            format!("unknown suggestion status {input:?}"),
        )),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::finish_ad_hoc_run;
    use lestuds_core::{SectionKind, UuidGen};
    use lestuds_store::{RunKind, RunStatus, Store};
    use rusqlite::Connection;
    use time::OffsetDateTime;

    #[test]
    fn a_failed_finish_marks_the_ad_hoc_run_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("t.db");
        let mut store = Store::open(&path).expect("store");
        store.migrate().expect("migrate");
        let section = store
            .insert_section_with_kind("AI", SectionKind::FastMoving, &UuidGen)
            .expect("section");
        let run = store
            .create_run(RunKind::Refresh, section.id, OffsetDateTime::UNIX_EPOCH)
            .expect("run");

        // Force the first terminal update to fail while allowing the fallback.
        let conn = Connection::open(&path).expect("connection");
        conn.execute_batch(
            "CREATE TRIGGER block_finished BEFORE UPDATE OF status ON runs \
             WHEN NEW.status = 'finished' BEGIN \
                 SELECT RAISE(ABORT, 'finish blocked'); \
             END;",
        )
        .expect("trigger");

        assert!(
            finish_ad_hoc_run(&store, run.id, 0).is_err(),
            "the failed finish is reported"
        );
        assert_eq!(
            store.get_run(run.id).expect("get run").expect("run").status,
            RunStatus::Failed,
            "the ad-hoc run is failed instead of left running"
        );
    }
}
