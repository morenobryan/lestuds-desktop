//! Changing an item's lane or kind after capture.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, UuidGen};
use lestuds_store::{Content, JobKind, Store, StoreError};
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

fn add(store: &Store, url: Option<&str>, medium: Medium) -> Item {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_string),
            title: "thing".to_string(),
            medium,
            section_id: None,
            est_minutes: None,
        },
        now(),
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    item
}

fn file(store: &Store, id: ItemId, lane: &str) {
    store
        .triage_item(&id.to_string(), lane, Some(5), &UuidGen, now())
        .expect("triage");
}

fn extract_jobs(store: &Store, id: ItemId) -> i64 {
    store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT count(*) FROM jobs WHERE item_id = ?1 AND kind = 'extract'",
                [id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("count")
}

fn clear_jobs(store: &Store, id: ItemId) {
    store
        .with_reader(|conn| conn.execute("DELETE FROM jobs WHERE item_id = ?1", [id.to_string()]))
        .expect("clear");
}

#[test]
fn refile_moves_a_queued_item_and_keeps_its_fields() {
    let (_dir, store) = migrated_store();
    let item = add(&store, Some("https://a.test/1"), Medium::Article);
    file(&store, item.id, "Rust");
    let before = store.get_item(item.id).unwrap().unwrap();
    let to = store.ensure_section("Books", &mut UuidGen, now()).unwrap();

    assert!(store.refile_item(item.id, to.id, now()).unwrap());
    let after = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(after.section_id, Some(to.id));
    assert_eq!(after.state, ItemState::Queued);
    assert_eq!(after.priority.to_bits(), before.priority.to_bits());
    assert_eq!(after.est_minutes, before.est_minutes);

    // The same lane again is a no-op.
    assert!(!store.refile_item(item.id, to.id, now()).unwrap());
}

#[test]
fn refile_works_for_a_reading_item() {
    let (_dir, store) = migrated_store();
    let item = add(&store, Some("https://a.test/1"), Medium::Article);
    file(&store, item.id, "Rust");
    store.open_item(item.id, now()).unwrap();
    let to = store.ensure_section("Books", &mut UuidGen, now()).unwrap();
    assert!(store.refile_item(item.id, to.id, now()).unwrap());
    let after = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(after.state, ItemState::Reading);
    assert_eq!(after.section_id, Some(to.id));
}

#[test]
fn refile_refuses_inbox_done_and_archived_items_and_dead_lanes() {
    let (_dir, store) = migrated_store();
    let to = store.ensure_section("Books", &mut UuidGen, now()).unwrap();
    let inbox = add(&store, Some("https://a.test/1"), Medium::Article);
    assert!(matches!(
        store.refile_item(inbox.id, to.id, now()),
        Err(StoreError::RefileNotAllowed(ItemState::Inbox))
    ));

    let done = add(&store, Some("https://a.test/2"), Medium::Article);
    file(&store, done.id, "Rust");
    store.complete_item(done.id, now()).unwrap();
    assert!(matches!(
        store.refile_item(done.id, to.id, now()),
        Err(StoreError::RefileNotAllowed(ItemState::Done))
    ));

    let live = add(&store, Some("https://a.test/3"), Medium::Article);
    file(&store, live.id, "Rust");
    store.archive_section(to.id, now()).unwrap();
    assert!(matches!(
        store.refile_item(live.id, to.id, now()),
        Err(StoreError::InvalidSection)
    ));
    assert!(matches!(
        store.refile_item(ItemId::new(), to.id, now()),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn set_medium_to_a_fetchable_kind_queues_extraction() {
    let (_dir, store) = migrated_store();
    let item = add(&store, Some("https://a.test/1"), Medium::Video);
    clear_jobs(&store, item.id);
    store
        .with_reader(|conn| {
            conn.execute(
                "UPDATE items SET extraction_status = 'manual' WHERE id = ?1",
                [item.id.to_string()],
            )
        })
        .unwrap();

    assert!(store.set_medium(item.id, Medium::Paper, now()).unwrap());
    let after = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(after.medium, Medium::Paper);
    assert_eq!(after.extraction_status, ExtractionStatus::Pending);
    assert_eq!(extract_jobs(&store, item.id), 1);

    // Same kind: no-op, no second job.
    assert!(!store.set_medium(item.id, Medium::Paper, now()).unwrap());
    // Article from paper keeps the one live job.
    assert!(store.set_medium(item.id, Medium::Article, now()).unwrap());
    assert_eq!(extract_jobs(&store, item.id), 1);
}

#[test]
fn set_medium_to_a_manual_kind_settles_and_cancels_the_live_job() {
    let (_dir, store) = migrated_store();
    let item = add(&store, Some("https://a.test/1"), Medium::Article);
    store.enqueue_job(JobKind::Extract, item.id, now()).unwrap();
    assert_eq!(extract_jobs(&store, item.id), 1);

    assert!(store.set_medium(item.id, Medium::Book, now()).unwrap());
    let after = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(after.medium, Medium::Book);
    assert_eq!(after.extraction_status, ExtractionStatus::Manual);
    assert_eq!(extract_jobs(&store, item.id), 0);
}

#[test]
fn set_medium_keeps_extracted_content_and_status() {
    let (_dir, store) = migrated_store();
    let item = add(&store, Some("https://a.test/1"), Medium::Article);
    store
        .put_content(
            item.id,
            &Content {
                html: "<p>hi</p>".to_string(),
                text: "hi".to_string(),
                word_count: 1,
            },
        )
        .unwrap();
    store
        .with_reader(|conn| {
            conn.execute(
                "UPDATE items SET extraction_status = 'ok' WHERE id = ?1",
                [item.id.to_string()],
            )
        })
        .unwrap();
    clear_jobs(&store, item.id);

    assert!(store.set_medium(item.id, Medium::Video, now()).unwrap());
    assert!(store.set_medium(item.id, Medium::Paper, now()).unwrap());
    let after = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(after.extraction_status, ExtractionStatus::Ok);
    assert_eq!(extract_jobs(&store, item.id), 0);
    assert!(store.get_content(item.id).unwrap().is_some());
}

#[test]
fn set_medium_refuses_a_urlless_item_becoming_a_url_kind() {
    let (_dir, store) = migrated_store();
    let item = add(&store, None, Medium::Book);
    assert!(matches!(
        store.set_medium(item.id, Medium::Video, now()),
        Err(StoreError::MediumNeedsUrl)
    ));
    assert!(store.set_medium(item.id, Medium::Project, now()).unwrap());
    assert!(store.set_medium(item.id, Medium::Course, now()).unwrap());
    let course = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(course.medium, Medium::Course);
    assert!(matches!(
        store.set_medium(ItemId::new(), Medium::Project, now()),
        Err(StoreError::NotFound)
    ));
}
