//! Adding an already-saved article again fetches it again: a bad first extraction (a
//! related-post card instead of the article) must be fixable without deleting the item.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{ExtractionStatus, Item, ItemId, Medium, NewItem};
use lestuds_store::{Content, ExtractionWrite, InsertOutcome, Store};
use rusqlite::Connection;
use time::OffsetDateTime;

const URL: &str = "https://example.com/post";

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

fn ts(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).expect("timestamp")
}

fn capture(store: &Store, medium: Medium, secs: i64) -> (InsertOutcome, Item) {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(URL.to_owned()),
            title: URL.to_owned(),
            medium,
            section_id: None,
            est_minutes: None,
        },
        ts(secs),
    )
    .unwrap();
    (store.insert_capture(&item, true).unwrap(), item)
}

/// Claim the next job and finish it as an extraction of `words` words.
fn extract(store: &Store, id: ItemId, words: u32, minutes: u32, secs: i64) {
    let job = store.claim_job(ts(secs)).unwrap().expect("an extract job");
    store
        .finish_extraction(
            job.id,
            id,
            &ExtractionWrite {
                source_url: URL.to_owned(),
                content: Content {
                    html: "<p>x</p>".to_owned(),
                    text: "x".to_owned(),
                    word_count: words,
                },
                title: "Post".to_owned(),
                byline: None,
                site: None,
                est_minutes: minutes,
            },
            ts(secs + 1),
        )
        .unwrap();
}

fn sql(dir: &tempfile::TempDir, statement: &str) {
    Connection::open(dir.path().join("t.db"))
        .unwrap()
        .execute_batch(statement)
        .unwrap();
}

#[test]
fn re_adding_an_extracted_article_queues_a_fresh_extraction() {
    let (_dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Article, 1_700_000_000);
    extract(&store, item.id, 27, 1, 1_700_000_010);
    assert!(store.claim_job(ts(1_700_000_020)).unwrap().is_none());

    let (outcome, _) = capture(&store, Medium::Article, 1_700_000_030);
    assert_eq!(outcome, InsertOutcome::Duplicate(item.id));
    let saved = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(saved.extraction_status, ExtractionStatus::Pending);
    assert!(store.claim_job(ts(1_700_000_040)).unwrap().is_some());
}

#[test]
fn re_adding_twice_queues_one_job() {
    let (_dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Article, 1_700_000_000);
    extract(&store, item.id, 27, 1, 1_700_000_010);
    capture(&store, Medium::Article, 1_700_000_030);
    capture(&store, Medium::Article, 1_700_000_031);
    assert!(store.claim_job(ts(1_700_000_040)).unwrap().is_some());
    assert!(store.claim_job(ts(1_700_000_041)).unwrap().is_none());
}

#[test]
fn a_re_extraction_replaces_the_estimate_extraction_wrote() {
    let (_dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Article, 1_700_000_000);
    extract(&store, item.id, 27, 1, 1_700_000_010);
    capture(&store, Medium::Article, 1_700_000_030);
    extract(&store, item.id, 3_923, 18, 1_700_000_040);

    let saved = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(saved.est_minutes, Some(18));
    assert_eq!(saved.total_minutes, Some(18));
    assert_eq!(saved.word_count, Some(3_923));
}

#[test]
fn a_re_extraction_keeps_an_estimate_the_user_set() {
    let (dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Article, 1_700_000_000);
    extract(&store, item.id, 27, 1, 1_700_000_010);
    sql(&dir, "UPDATE items SET est_minutes = 45");
    capture(&store, Medium::Article, 1_700_000_030);
    extract(&store, item.id, 3_923, 18, 1_700_000_040);

    let saved = store.get_item(item.id).unwrap().unwrap();
    assert_eq!(saved.est_minutes, Some(45));
    assert_eq!(saved.total_minutes, Some(18));
}

#[test]
fn reading_progress_restarts_when_the_text_changes_length_a_lot() {
    let (dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Article, 1_700_000_000);
    extract(&store, item.id, 27, 1, 1_700_000_010);
    sql(&dir, "UPDATE items SET progress = 1.0");
    capture(&store, Medium::Article, 1_700_000_030);
    extract(&store, item.id, 3_923, 18, 1_700_000_040);
    let saved = store.get_item(item.id).unwrap().unwrap();
    assert!(saved.progress.abs() < f64::EPSILON, "{}", saved.progress);
}

#[test]
fn reading_progress_survives_a_re_extraction_of_similar_length() {
    let (dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Article, 1_700_000_000);
    extract(&store, item.id, 1_000, 5, 1_700_000_010);
    sql(&dir, "UPDATE items SET progress = 0.5");
    capture(&store, Medium::Article, 1_700_000_030);
    extract(&store, item.id, 1_100, 5, 1_700_000_040);
    let saved = store.get_item(item.id).unwrap().unwrap();
    assert!(
        (saved.progress - 0.5).abs() < f64::EPSILON,
        "{}",
        saved.progress
    );
}

#[test]
fn re_adding_a_book_fetches_nothing() {
    let (_dir, store) = migrated_store();
    let (_, item) = capture(&store, Medium::Book, 1_700_000_000);
    // The worker settles a book as manual without fetching.
    let job = store.claim_job(ts(1_700_000_010)).unwrap().expect("job");
    store
        .finish_manual_extraction(job.id, item.id, ts(1_700_000_011))
        .unwrap();
    capture(&store, Medium::Book, 1_700_000_030);
    assert!(store.claim_job(ts(1_700_000_040)).unwrap().is_none());
}
