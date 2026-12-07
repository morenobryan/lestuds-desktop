//! Lane management: create, rename, colour, reorder and archive.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{ItemId, ItemState, Section, UuidGen};
use lestuds_store::{ItemFilter, MoveDirection, Store, StoreError};
use time::OffsetDateTime;

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("timestamp")
}

fn lane(store: &Store, name: &str) -> Section {
    store.create_section(name, &UuidGen).expect("create lane")
}

fn names(store: &Store) -> Vec<String> {
    store
        .list_sections()
        .expect("list")
        .into_iter()
        .map(|s| s.name)
        .collect()
}

/// File a fresh item into `lane_name` and return its id.
fn file_item(store: &Store, lane_name: &str, url: &str) -> ItemId {
    use lestuds_core::{ExtractionStatus, Item, Medium};
    let t = now();
    let item = Item {
        id: ItemId::new(),
        url: Some(url.to_string()),
        title: url.to_string(),
        byline: None,
        site: None,
        medium: Medium::Article,
        section_id: None,
        est_minutes: Some(5),
        total_minutes: None,
        state: ItemState::Inbox,
        priority: 1.0,
        progress: 0.0,
        position_hint: None,
        total_pages: None,
        snoozed_until: None,
        extraction_status: ExtractionStatus::Pending,
        word_count: None,
        notes: None,
        added_at: t,
        last_opened_at: None,
        started_at: None,
        finished_at: None,
        updated_at: t,
    };
    store.insert_item(&item).expect("insert");
    store
        .triage_item(&item.id.to_string(), lane_name, Some(5), &UuidGen, t)
        .expect("triage");
    item.id
}

#[test]
fn create_appends_and_refuses_blank_and_duplicate_names() {
    let (_dir, store) = migrated_store();
    lane(&store, "Rust");
    let second = lane(&store, "  Swift  ");
    assert_eq!(second.name, "Swift");
    assert_eq!(second.colour, None);
    assert_eq!(names(&store), ["Rust", "Swift"]);
    assert!(matches!(
        store.create_section("rust", &UuidGen),
        Err(StoreError::DuplicateSection)
    ));
    assert!(matches!(
        store.create_section("   ", &UuidGen),
        Err(StoreError::InvalidSectionName)
    ));
}

#[test]
fn rename_validates_and_allows_a_case_only_change() {
    let (_dir, store) = migrated_store();
    let rust = lane(&store, "Rust");
    lane(&store, "Swift");
    let renamed = store.rename_section(rust.id, "rust").expect("case only");
    assert_eq!(renamed.name, "rust");
    assert!(matches!(
        store.rename_section(rust.id, " SWIFT "),
        Err(StoreError::DuplicateSection)
    ));
    assert!(matches!(
        store.rename_section(rust.id, " "),
        Err(StoreError::InvalidSectionName)
    ));
    let renamed = store.rename_section(rust.id, "Systems").expect("rename");
    assert_eq!(renamed.name, "Systems");
    assert_eq!(names(&store), ["Systems", "Swift"]);
    // The old name is free again and the lookup key follows the new name.
    assert_eq!(lane(&store, "Rust").name, "Rust");
}

#[test]
fn colour_round_trips_and_is_range_checked() {
    let (_dir, store) = migrated_store();
    let rust = lane(&store, "Rust");
    store.set_section_colour(rust.id, Some(5)).expect("colour");
    assert_eq!(store.list_sections().unwrap()[0].colour, Some(5));
    assert_eq!(store.get_section(rust.id).unwrap().unwrap().colour, Some(5));
    assert!(matches!(
        store.set_section_colour(rust.id, Some(8)),
        Err(StoreError::InvalidColour)
    ));
    store.set_section_colour(rust.id, None).expect("automatic");
    assert_eq!(store.list_sections().unwrap()[0].colour, None);
}

#[test]
fn move_swaps_neighbours_closes_gaps_and_stops_at_the_ends() {
    let (_dir, store) = migrated_store();
    let a = lane(&store, "A");
    let b = lane(&store, "B");
    let c = lane(&store, "C");
    assert!(store.move_section(c.id, MoveDirection::Up).unwrap());
    assert_eq!(names(&store), ["A", "C", "B"]);
    assert!(!store.move_section(a.id, MoveDirection::Up).unwrap());
    assert!(!store.move_section(b.id, MoveDirection::Down).unwrap());
    assert!(store.move_section(a.id, MoveDirection::Down).unwrap());
    assert_eq!(names(&store), ["C", "A", "B"]);
    let positions: Vec<i32> = store
        .list_sections()
        .unwrap()
        .iter()
        .map(|s| s.position)
        .collect();
    assert_eq!(positions, [0, 1, 2]);
}

#[test]
fn archive_returns_live_items_to_the_inbox_and_frees_the_name() {
    let (_dir, store) = migrated_store();
    let rust = lane(&store, "Rust");
    lane(&store, "Swift");
    store.set_focus(Some(rust.id)).unwrap();
    let queued = file_item(&store, "Rust", "https://example.com/one");
    let done = file_item(&store, "Rust", "https://example.com/two");
    store.complete_item(done, now()).expect("complete");

    let archived = store.archive_section(rust.id, now()).expect("archive");
    assert_eq!(archived.moved, [queued]);

    let back = store.get_item(queued).unwrap().unwrap();
    assert_eq!(back.state, ItemState::Inbox);
    assert_eq!(back.section_id, None);
    assert_eq!(back.est_minutes, Some(5));
    let kept = store.get_item(done).unwrap().unwrap();
    assert_eq!(kept.state, ItemState::Done);
    assert_eq!(kept.section_id, Some(rust.id));

    assert_eq!(names(&store), ["Swift"]);
    assert!(store.get_section(rust.id).unwrap().is_none());
    assert!(store.list_sections().unwrap().iter().all(|s| !s.is_focus));
    let inbox = store
        .list_items(&ItemFilter::default())
        .unwrap()
        .items
        .into_iter()
        .filter(|i| i.state == ItemState::Inbox)
        .count();
    assert_eq!(inbox, 1);

    // The name is reusable and creates a distinct lane.
    let again = lane(&store, "Rust");
    assert_ne!(again.id, rust.id);
    assert!(matches!(
        store.archive_section(rust.id, now()),
        Err(StoreError::InvalidSection)
    ));
}
