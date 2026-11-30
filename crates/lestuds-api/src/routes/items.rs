//! Capture, item listing, search, lookup and content routes.

use std::str::FromStr;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use lestuds_core::{
    canonicalize, Clock, IdGen, Item, ItemId, ItemState, Medium, NewItem, SectionId, SystemClock,
    UuidGen,
};
use lestuds_store::{Cursor, ItemFilter};
use serde::Deserialize;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{
    dto::{CaptureRequest, ContentResponse, ForceQuery, ItemPage, SearchHitDto, SearchPage},
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    state::AppState,
};

/// Default page size when the caller does not specify one.
const DEFAULT_LIMIT: u32 = 100;

/// Upper bound accepted on a page, matching the store.
const MAX_LIMIT: u32 = 500;

/// Query parameters accepted by `GET /api/v1/items`.
#[derive(Debug, Default, Deserialize)]
pub struct ItemQuery {
    state: Option<String>,
    section: Option<String>,
    since: Option<String>,
    q: Option<String>,
    limit: Option<u32>,
    cursor: Option<String>,
}

/// `GET /api/v1/items` — a keyset page, or bm25 hits when `q` is non-empty.
#[allow(clippy::unused_async)]
pub async fn list(
    State(state): State<AppState>,
    Query(query): Query<ItemQuery>,
) -> Result<Response, ApiError> {
    let filter_state = query.state.as_deref().map(parse_state).transpose()?;
    let filter_section = query.section.as_deref().map(parse_section).transpose()?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    if let Some(query_text) = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        return Ok(Json(search_page(
            &state,
            query_text,
            filter_state,
            filter_section,
            limit,
        )?)
        .into_response());
    }

    let since = query.since.as_deref().map(parse_since).transpose()?;
    let page = state
        .store
        .list_items(&ItemFilter {
            state: filter_state,
            section: filter_section,
            since,
            limit,
            cursor: query.cursor.map(Cursor),
        })
        .map_err(ApiError::from_store)?;

    Ok(Json(ItemPage {
        items: page.items,
        next: page.next.map(|cursor| cursor.0),
    })
    .into_response())
}

/// Build the bm25 hit shape, applying state/section filters and the limit.
///
/// `since` and `cursor` are deliberately ignored: search is not paginated. When a
/// filter is present the store is asked for the maximum number of hits so filtering
/// does not silently truncate the result before the requested page size.
fn search_page(
    state: &AppState,
    query: &str,
    filter_state: Option<ItemState>,
    filter_section: Option<SectionId>,
    limit: u32,
) -> Result<SearchPage, ApiError> {
    let filtered = filter_state.is_some() || filter_section.is_some();
    let fetch_limit = if filtered { MAX_LIMIT } else { limit };
    let hits = state
        .store
        .search(query, fetch_limit)
        .map_err(ApiError::from_store)?;

    let mut items = Vec::new();
    for hit in hits {
        if items.len() >= usize::try_from(limit).unwrap_or(usize::MAX) {
            break;
        }
        let Some(item) = state
            .store
            .get_item(hit.item_id)
            .map_err(ApiError::from_store)?
        else {
            continue;
        };
        if filter_state.is_some_and(|expected| item.state != expected) {
            continue;
        }
        if filter_section.is_some_and(|expected| item.section_id != Some(expected)) {
            continue;
        }
        items.push(SearchHitDto {
            item,
            snippet: hit.snippet,
            score: hit.score,
        });
    }

    Ok(SearchPage { items, next: None })
}

/// `POST /api/v1/items` — capture a URL or create a manual book/project.
#[allow(clippy::too_many_lines)]
pub async fn capture(
    State(state): State<AppState>,
    Query(force): Query<ForceQuery>,
    Json(request): Json<CaptureRequest>,
) -> Result<(StatusCode, Json<Item>), ApiError> {
    let now = SystemClock.now();
    let ids = UuidGen;
    let explicit_section = request.section_id.is_some() || request.section_name.is_some();
    let section_id = choose_section(&state, &request, now).await?;
    let item = build_item(&request, &ids, section_id, now)?;

    match state
        .store
        .insert_capture(&item, force.force)
        .map_err(ApiError::from_store)?
    {
        lestuds_store::InsertOutcome::Created => {
            let stored = state
                .store
                .get_item(item.id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::internal("internal", "captured item disappeared"))?;
            if let (true, Some(section)) = (explicit_section, section_id) {
                remember_default_section(&state, section).await;
            }
            let _ = state
                .events
                .send(ChangeEvent::new(ChangeKind::Captured).for_item(stored.id));
            Ok((StatusCode::CREATED, Json(stored)))
        }
        lestuds_store::InsertOutcome::Duplicate(existing) if force.force => {
            let stored = state
                .store
                .get_item(existing)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "item not found"))?;
            let _ = state
                .events
                .send(ChangeEvent::new(ChangeKind::Captured).for_item(stored.id));
            Ok((StatusCode::OK, Json(stored)))
        }
        lestuds_store::InsertOutcome::Duplicate(existing) => Err(ApiError::conflict(
            "duplicate",
            "an item with this URL already exists",
        )
        .with_details(serde_json::json!({ "existing_item_id": existing.to_string() }))),
    }
}

/// `GET /api/v1/items/{id}` — accepts a full UUID or an unambiguous prefix.
#[allow(clippy::unused_async)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Item>, ApiError> {
    let id = state
        .store
        .resolve_item_id(&id)
        .map_err(ApiError::from_store)?;
    let item = state
        .store
        .get_item(id)
        .map_err(ApiError::from_store)?
        .ok_or_else(|| ApiError::not_found("not_found", "item not found"))?;
    Ok(Json(item))
}

/// `GET /api/v1/items/{id}/content` — stored HTML, text and word count.
#[allow(clippy::unused_async)]
pub async fn content(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ContentResponse>, ApiError> {
    let id = state
        .store
        .resolve_item_id(&id)
        .map_err(ApiError::from_store)?;
    let content = state
        .store
        .get_content(id)
        .map_err(ApiError::from_store)?
        .ok_or_else(|| ApiError::not_found("not_found", "content not found"))?;
    Ok(Json(ContentResponse::from(content)))
}

/// Resolve an explicit section, create one by name, or apply the auto-file default.
async fn choose_section(
    state: &AppState,
    request: &CaptureRequest,
    now: OffsetDateTime,
) -> Result<Option<SectionId>, ApiError> {
    match (
        request.section_id.as_deref(),
        request.section_name.as_deref(),
    ) {
        (Some(_), Some(_)) => Err(ApiError::bad_request(
            "invalid_section",
            "supply either section_id or section_name, not both",
        )),
        (Some(raw), None) => {
            let id = SectionId::from_str(raw).map_err(|_| {
                ApiError::bad_request("invalid_section", "section id must be a UUID")
            })?;
            if state
                .store
                .get_section(id)
                .map_err(ApiError::from_store)?
                .is_none()
            {
                return Err(ApiError::not_found("not_found", "section not found"));
            }
            Ok(Some(id))
        }
        (None, Some(name)) => {
            let mut ids = UuidGen;
            let section = state
                .store
                .ensure_section(name, &mut ids, now)
                .map_err(ApiError::from_store)?;
            Ok(Some(section.id))
        }
        (None, None) => auto_file_section(state).await,
    }
}

/// Use the configured default lane when auto-file is on, or fall back to the inbox.
async fn auto_file_section(state: &AppState) -> Result<Option<SectionId>, ApiError> {
    let config = state.config.read().await;
    if !config.auto_file_captures {
        return Ok(None);
    }
    let Some(default_section) = config.default_section_id else {
        return Ok(None);
    };
    drop(config);

    if state
        .store
        .get_section(default_section)
        .map_err(ApiError::from_store)?
        .is_some()
    {
        Ok(Some(default_section))
    } else {
        clear_default_section(state, default_section).await;
        Ok(None)
    }
}

/// Clear a default section that is missing or archived, persisting the change.
async fn clear_default_section(state: &AppState, expected: SectionId) {
    let snapshot = {
        let mut config = state.config.write().await;
        if config.default_section_id != Some(expected) {
            return;
        }
        config.default_section_id = None;
        config.clone()
    };
    let _ = snapshot.save(&state.home);
}

/// Remember the last explicitly chosen lane, as the settings contract requires.
async fn remember_default_section(state: &AppState, section: SectionId) {
    let snapshot = {
        let mut config = state.config.write().await;
        if config.default_section_id == Some(section) {
            return;
        }
        config.default_section_id = Some(section);
        config.clone()
    };
    let _ = snapshot.save(&state.home);
}

/// Build the core item from the capture payload, canonicalizing any URL.
fn build_item(
    request: &CaptureRequest,
    ids: &dyn IdGen,
    section_id: Option<SectionId>,
    now: OffsetDateTime,
) -> Result<Item, ApiError> {
    let url = request
        .url
        .as_deref()
        .map(canonicalize)
        .transpose()
        .map_err(|error| ApiError::bad_request("invalid_url", error.to_string()))?
        .map(|canonical| canonical.url);
    let title = request
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| url.clone())
        .unwrap_or_default();
    let medium = request.medium.unwrap_or(Medium::Article);

    let mut item = Item::new(
        ItemId::from(ids.new_id()),
        NewItem {
            url,
            title,
            medium,
            section_id,
            est_minutes: request.est_minutes,
        },
        now,
    )
    .map_err(|error| ApiError::from_item(&error))?;
    item.byline.clone_from(&request.byline);
    item.site.clone_from(&request.site);
    item.total_minutes = request.total_minutes;
    Ok(item)
}

fn parse_state(input: &str) -> Result<ItemState, ApiError> {
    match input {
        "inbox" => Ok(ItemState::Inbox),
        "queued" => Ok(ItemState::Queued),
        "reading" => Ok(ItemState::Reading),
        "done" => Ok(ItemState::Done),
        "archived" => Ok(ItemState::Archived),
        _ => Err(ApiError::bad_request(
            "invalid_state",
            format!("unknown item state {input:?}"),
        )),
    }
}

fn parse_section(input: &str) -> Result<SectionId, ApiError> {
    SectionId::from_str(input)
        .map_err(|_| ApiError::bad_request("invalid_section", "section must be a UUID"))
}

fn parse_since(input: &str) -> Result<OffsetDateTime, ApiError> {
    OffsetDateTime::parse(input, &Rfc3339)
        .map_err(|_| ApiError::bad_request("invalid_since", "since must be RFC 3339"))
}
