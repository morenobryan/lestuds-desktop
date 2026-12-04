//! SPIKE: read-only C ABI that lets the SwiftUI prototype show the real bench.
//!
//! One call composes the bench exactly as the desktop does (core `compose` over
//! queued and reading items) and returns it as JSON. The caller frees the string.

use std::ffi::{c_char, CStr, CString};
use std::path::Path;

use lestuds_core::{compose, Item, ItemState, Medium, Moment, Place, PlacePolicy};
use lestuds_store::{ItemFilter, Store, StoreError};
use serde_json::{json, Value};
use time::OffsetDateTime;

fn items(store: &Store, state: ItemState) -> Result<Vec<Item>, StoreError> {
    let mut filter = ItemFilter {
        state: Some(state),
        ..ItemFilter::default()
    };
    let mut out = Vec::new();
    loop {
        let page = store.list_items(&filter)?;
        out.extend(page.items);
        match page.next {
            Some(next) => filter.cursor = Some(next),
            None => return Ok(out),
        }
    }
}

const fn medium(m: Medium) -> &'static str {
    match m {
        Medium::Article => "article",
        Medium::Paper => "paper",
        Medium::Video => "video",
        Medium::Book => "book",
        Medium::Project => "project",
    }
}

const fn state(s: ItemState) -> &'static str {
    match s {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

/// Compose the bench for a moment and describe it as JSON.
///
/// # Errors
///
/// Returns the store error if the database cannot be opened or read.
pub fn bench_json(home: &Path, minutes: Option<u32>, place: Place) -> Result<Value, StoreError> {
    let store = Store::open_existing(&lestuds_store::paths::database_path(home))?;
    let mut all = items(&store, ItemState::Queued)?;
    all.extend(items(&store, ItemState::Reading)?);
    let sections = store.list_sections()?;
    let moment = Moment {
        minutes,
        place,
        section: None,
    };
    let bench = compose(
        &all,
        &sections,
        &moment,
        OffsetDateTime::now_utc(),
        &PlacePolicy::default(),
    );
    let rows: Vec<Value> = bench
        .entries
        .iter()
        .filter_map(|entry| all.iter().find(|item| item.id == entry.item_id))
        .map(|item| {
            json!({
                "id": item.id.to_string(),
                "title": item.title,
                "medium": medium(item.medium),
                "lane": item.section_id.map(|id| id.to_string()),
                "state": state(item.state),
                "estimate": item.est_minutes,
                "progress": item.progress,
            })
        })
        .collect();
    let lanes: Vec<Value> = sections
        .iter()
        .map(|s| json!({ "id": s.id.to_string(), "name": s.name, "isFocus": s.is_focus }))
        .collect();
    Ok(json!({
        "rows": rows,
        "lanes": lanes,
        "excludedByPlace": bench.excluded_by_place,
        "snoozed": bench.snoozed,
        "inbox": items(&store, ItemState::Inbox)?.len(),
    }))
}

/// C entry point: `minutes < 0` means 60+; `place` is 0 desk, 1 phone, 2 bed.
/// Returns JSON (`{"error": ...}` on failure); free it with `lestuds_free_string`.
///
/// # Safety
///
/// `home` must be a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn lestuds_bench_json(
    home: *const c_char,
    minutes: i32,
    place: u8,
) -> *mut c_char {
    let home = unsafe { CStr::from_ptr(home) }
        .to_string_lossy()
        .into_owned();
    let place = match place {
        1 => Place::Phone,
        2 => Place::Bed,
        _ => Place::Desk,
    };
    let minutes = u32::try_from(minutes).ok();
    let value = bench_json(Path::new(&home), minutes, place)
        .unwrap_or_else(|error| json!({ "error": error.to_string() }));
    CString::new(value.to_string()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Free a string returned by this library.
///
/// # Safety
///
/// `s` must come from `lestuds_bench_json` and not be freed twice.
#[no_mangle]
pub unsafe extern "C" fn lestuds_free_string(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}
