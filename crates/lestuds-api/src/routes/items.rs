//! Capture, item listing, search, lookup and content routes.

use std::str::FromStr;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use lestuds_core::{
    canonicalize, Clock, IdGen, Item, ItemId, ItemState, Medium, NewItem, SectionId, SystemClock,
    UuidGen,
};
use lestuds_store::{CaptureReceipt, Cursor, ItemFilter, Store};
use serde::Deserialize;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{
    captures::{CaptureRecord, DefaultLaneChange},
    config_store::update_config,
    dto::{
        content_response, CaptureRequest, ContentResponse, ForceQuery, ItemPage, SearchHit,
        SearchPage,
    },
    error::ApiError,
    events::{ChangeEvent, ChangeKind},
    extract::{ApiJson, ApiQuery},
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
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ItemQuery>,
) -> Result<Response, ApiError> {
    let filter_state = query.state.as_deref().map(parse_state).transpose()?;
    let filter_section = query.section.as_deref().map(parse_section).transpose()?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    if let Some(raw_query) = query.q.as_deref() {
        let query_text = raw_query.trim();
        // A present-but-empty `q` still uses the documented search hit shape; it
        // never silently switches to an unfiltered item page.
        if query_text.is_empty() {
            return Ok(Json(SearchPage {
                items: Vec::new(),
                next: None,
            })
            .into_response());
        }
        let query_text = query_text.to_owned();
        let page = state
            .blocking(move |store| {
                search_page(store, &query_text, filter_state, filter_section, limit)
            })
            .await??;
        return Ok(Json(page).into_response());
    }

    let since = query.since.as_deref().map(parse_since).transpose()?;
    let filter = ItemFilter {
        state: filter_state,
        section: filter_section,
        since,
        limit,
        cursor: query.cursor.map(Cursor),
    };
    let page = state
        .blocking(move |store| store.list_items(&filter).map_err(ApiError::from_store))
        .await??;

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
    store: &Store,
    query: &str,
    filter_state: Option<ItemState>,
    filter_section: Option<SectionId>,
    limit: u32,
) -> Result<SearchPage, ApiError> {
    // DEFERRED(M4): filters run over at most MAX_LIMIT bm25 hits, so a filtered
    // result beyond the first 500 matches can miss hits. A filtered store search
    // can replace this if search volumes grow.
    let filtered = filter_state.is_some() || filter_section.is_some();
    let fetch_limit = if filtered { MAX_LIMIT } else { limit };
    let hits = store
        .search(query, fetch_limit)
        .map_err(ApiError::from_store)?;

    let mut items = Vec::new();
    for hit in hits {
        if items.len() >= usize::try_from(limit).unwrap_or(usize::MAX) {
            break;
        }
        let Some(item) = store.get_item(hit.item_id).map_err(ApiError::from_store)? else {
            continue;
        };
        if filter_state.is_some_and(|expected| item.state != expected) {
            continue;
        }
        if filter_section.is_some_and(|expected| item.section_id != Some(expected)) {
            continue;
        }
        items.push(SearchHit {
            item,
            snippet: lestuds_store::bracket_snippet(&hit.snippet),
            score: hit.score,
        });
    }

    Ok(SearchPage { items, next: None })
}

/// `POST /api/v1/items` — capture a URL or create a manual book/project/course/podcast.
pub async fn capture(
    State(state): State<AppState>,
    ApiQuery(force): ApiQuery<ForceQuery>,
    ApiJson(request): ApiJson<CaptureRequest>,
) -> Result<(StatusCode, Json<Item>), ApiError> {
    let now = SystemClock.now();
    let ids = UuidGen;
    if request.section_id.is_some() && request.section_name.is_some() {
        return Err(ApiError::bad_request(
            "invalid_section",
            "supply either section_id or section_name, not both",
        ));
    }
    let explicit_section = request.section_id.is_some() || request.section_name.is_some();

    if let Some(section_name) = request.section_name.as_deref() {
        // Build without a section so an invalid URL/title/medium fails before the
        // store opens a transaction. The store checks duplicates and only then
        // finds or creates the named section.
        let item = build_item(&request, &ids, None, now)?;
        let section_name = section_name.to_owned();
        let force_flag = force.force;
        let (item, receipt) = state
            .blocking(move |store| {
                let receipt = store
                    .capture_receipt_in_named_section(&item, &section_name, force_flag, &ids, now)
                    .map_err(ApiError::from_store)?;
                Ok::<_, ApiError>((item, receipt))
            })
            .await??;
        return finish_capture(&state, &item, receipt, explicit_section, force.force).await;
    }

    let section_id = choose_section(&state, &request).await?;
    let item = build_item(&request, &ids, section_id, now)?;
    let force_flag = force.force;
    let (item, receipt) = state
        .blocking(move |store| {
            let receipt = store
                .capture_receipt(&item, force_flag)
                .map_err(ApiError::from_store)?;
            Ok::<_, ApiError>((item, receipt))
        })
        .await??;
    finish_capture(&state, &item, receipt, explicit_section, force.force).await
}

/// Turn an insert outcome into the capture response, emitting only on success.
///
/// The undo baseline comes from the insert's own receipt and the item the capture
/// built, never from a later read, so an edit that lands between the insert and
/// this function cannot become the thing undo compares against.
async fn finish_capture(
    state: &AppState,
    item: &Item,
    receipt: CaptureReceipt,
    explicit_section: bool,
    force: bool,
) -> Result<(StatusCode, Json<Item>), ApiError> {
    match receipt.outcome {
        lestuds_store::InsertOutcome::Created => {
            let section_id = receipt
                .section
                .as_ref()
                .map_or(item.section_id, |s| Some(s.id));
            let item_id = item.id;
            let stored = state
                .blocking(move |store| {
                    store
                        .get_item(item_id)
                        .map_err(ApiError::from_store)?
                        .ok_or_else(|| ApiError::internal("internal", "captured item disappeared"))
                })
                .await??;
            let mut record = CaptureRecord::new(
                SystemClock.now(),
                section_id,
                receipt.priority,
                item.title.clone(),
                item.est_minutes,
            );
            if let (true, Some(section)) = (explicit_section, section_id) {
                record.default_lane = remember_default_section(state, section).await;
            }
            state.captures.record(item.id, record);
            let _ = state
                .events
                .send(ChangeEvent::new(ChangeKind::Captured).for_item(stored.id));
            state.extraction_trigger.notify_one();
            Ok((StatusCode::CREATED, Json(stored)))
        }
        lestuds_store::InsertOutcome::Duplicate(existing) if force => {
            // A forced duplicate returns the existing item and re-arms extraction;
            // it never creates a section or changes the last-used default.
            let stored = state
                .blocking(move |store| {
                    store
                        .get_item(existing)
                        .map_err(ApiError::from_store)?
                        .ok_or_else(|| ApiError::not_found("not_found", "item not found"))
                })
                .await??;
            let _ = state
                .events
                .send(ChangeEvent::new(ChangeKind::Captured).for_item(stored.id));
            state.extraction_trigger.notify_one();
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
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Item>, ApiError> {
    let item = state
        .blocking(move |store| {
            let id = store.resolve_item_id(&id).map_err(ApiError::from_store)?;
            store
                .get_item(id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "item not found"))
        })
        .await??;
    Ok(Json(item))
}

/// `GET /api/v1/items/{id}/content` — stored HTML, text and word count.
pub async fn content(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ContentResponse>, ApiError> {
    let content = state
        .blocking(move |store| {
            let id = store.resolve_item_id(&id).map_err(ApiError::from_store)?;
            store
                .get_content(id)
                .map_err(ApiError::from_store)?
                .ok_or_else(|| ApiError::not_found("not_found", "content not found"))
        })
        .await??;
    Ok(Json(content_response(content)))
}

/// Resolve an explicit section id, or apply the auto-file default.
///
/// Named sections do not go through here: they are created inside the capture
/// transaction so a failed or duplicate insert leaves no section behind.
async fn choose_section(
    state: &AppState,
    request: &CaptureRequest,
) -> Result<Option<SectionId>, ApiError> {
    match request.section_id.as_deref() {
        Some(raw) => {
            let id = SectionId::from_str(raw).map_err(|_| {
                ApiError::bad_request("invalid_section", "section id must be a UUID")
            })?;
            let exists = state
                .blocking(move |store| store.get_section(id).map_err(ApiError::from_store))
                .await??
                .is_some();
            if !exists {
                return Err(ApiError::not_found("not_found", "section not found"));
            }
            Ok(Some(id))
        }
        None => auto_file_section(state).await,
    }
}

/// Use the configured default lane when auto-file is on, or fall back to the inbox.
///
/// Routing is resolved by the store-level [`Config::capture_destination`] helper so
/// the app and the CLI's direct path apply the same rules.
async fn auto_file_section(state: &AppState) -> Result<Option<SectionId>, ApiError> {
    let config = state.config.read().await.clone();
    let destination = state
        .blocking(move |store| {
            config
                .capture_destination(store)
                .map_err(ApiError::from_store)
        })
        .await??;
    if let Some(stale) = destination.stale_default {
        clear_default_section(state, stale).await;
    }
    Ok(destination.section_id)
}

/// Clear a default section that is missing or archived, persisting the change.
async fn clear_default_section(state: &AppState, expected: SectionId) {
    // Best effort: a config write failure must not turn a capture into an error.
    // DEFERRED(M3): log the failure once the app has a logging surface.
    let _ = update_config(&state.home, &state.config, &state.config_lock, |config| {
        if config.default_section_id == Some(expected) {
            config.default_section_id = None;
        }
    })
    .await;
}

/// Remember the last explicitly chosen lane, as the settings contract requires.
///
/// Returns the change when it actually altered the default, so an undo can put it
/// back.
async fn remember_default_section(
    state: &AppState,
    section: SectionId,
) -> Option<DefaultLaneChange> {
    // Best effort: the capture already succeeded, so a config write failure is
    // ignored. DEFERRED(M3): log it once the app has a logging surface.
    let mut previous = None;
    let changed = update_config(&state.home, &state.config, &state.config_lock, |config| {
        previous = config.default_section_id;
        config.default_section_id = Some(section);
    })
    .await;
    matches!(changed, Ok(true)).then_some(DefaultLaneChange {
        previous,
        set: section,
    })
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
