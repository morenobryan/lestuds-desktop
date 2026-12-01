//! The unified review queue: pending suggestions and audit verdicts.
//!
//! The store returns the rows oldest first; this handler adds the display fields
//! the review screen needs without changing the stored records.

use axum::{extract::State, Json};
use lestuds_store::{ReviewFilter, Suggestion, Verdict};
use serde::Deserialize;

use crate::{
    dto::{ReviewQueueDto, ReviewSuggestionDto, ReviewVerdictDto, SuggestionDto, VerdictDto},
    error::ApiError,
    extract::ApiQuery,
    state::AppState,
};

/// Query parameters accepted by `GET /api/v1/reviews`.
#[derive(Debug, Default, Deserialize)]
pub struct ReviewQuery {
    status: Option<String>,
}

/// `GET /api/v1/reviews` — pending suggestions and verdicts, oldest first.
#[allow(clippy::unused_async)]
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ReviewQuery>,
) -> Result<Json<ReviewQueueDto>, ApiError> {
    let filter = match query.status.as_deref() {
        None | Some("pending") => ReviewFilter::Pending,
        Some("all") => ReviewFilter::All,
        Some(other) => {
            return Err(ApiError::bad_request(
                "invalid_status",
                format!("unknown review status {other:?}"),
            ));
        }
    };
    let queue = state
        .store
        .review_queue(filter)
        .map_err(ApiError::from_store)?;

    let suggestions = queue
        .suggestions
        .into_iter()
        .map(|suggestion| review_suggestion(&state, suggestion))
        .collect::<Result<Vec<_>, _>>()?;
    let verdicts = queue
        .verdicts
        .into_iter()
        .map(|verdict| review_verdict(&state, verdict))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Json(ReviewQueueDto {
        suggestions,
        verdicts,
    }))
}

/// Add the section name and duplicate target title to a suggestion entry.
fn review_suggestion(
    state: &AppState,
    suggestion: Suggestion,
) -> Result<ReviewSuggestionDto, ApiError> {
    let section_name = state
        .store
        .get_section(suggestion.section_id)
        .map_err(ApiError::from_store)?
        .map(|section| section.name);
    let existing_item_title = match suggestion.existing_item_id {
        Some(id) => state
            .store
            .get_item(id)
            .map_err(ApiError::from_store)?
            .map(|item| item.title),
        None => None,
    };
    Ok(ReviewSuggestionDto {
        suggestion: SuggestionDto::from(suggestion),
        section_name,
        existing_item_title,
    })
}

/// Add the judged item's title and section name to a verdict entry.
fn review_verdict(state: &AppState, verdict: Verdict) -> Result<ReviewVerdictDto, ApiError> {
    let item = state
        .store
        .get_item(verdict.item_id)
        .map_err(ApiError::from_store)?;
    let (section_name, item_title) = match item {
        Some(item) => {
            let section_name = match item.section_id {
                Some(id) => state
                    .store
                    .get_section(id)
                    .map_err(ApiError::from_store)?
                    .map(|section| section.name),
                None => None,
            };
            (section_name, Some(item.title))
        }
        None => (None, None),
    };
    Ok(ReviewVerdictDto {
        verdict: VerdictDto::from(verdict),
        section_name,
        item_title,
    })
}
