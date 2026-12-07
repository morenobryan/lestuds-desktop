//! `Store::create_item`: one transaction creates the item, and either stores previewed
//! content (extraction `ok`) or queues extraction.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{ExtractionStatus, Item, ItemId, Medium, NewItem};
use lestuds_store::{Content, ExtractionWrite, InsertOutcome, NewCapture, Store};
use time::OffsetDateTime;

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000).expect("ts")
}

fn item(url: Option<&str>, medium: Medium, title: &str, est: Option<u32>) -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_owned),
            title: title.to_owned(),
            medium,
            section_id: None,
            est_minutes: est,
        },
        now(),
    )
    .expect("item")
}

fn write(url: &str) -> ExtractionWrite {
    ExtractionWrite {
        source_url: url.to_owned(),
        content: Content {
            html: "<p>zebra stripes</p>".to_owned(),
            text: "zebra stripes".to_owned(),
            word_count: 2,
        },
        title: "Page title".to_owned(),
        byline: Some("Jane".to_owned()),
        site: Some("example.com".to_owned()),
        est_minutes: 7,
    }
}

#[test]
fn with_content_stores_it_and_queues_no_job() {
    let (_dir, store) = migrated_store();
    let mut it = item(
        Some("https://example.com/a"),
        Medium::Article,
        "My title",
        None,
    );
    it.notes = Some("why".to_owned());
    let receipt = store
        .create_item(&NewCapture {
            item: it.clone(),
            content: Some(write("https://example.com/a")),
            recover_duplicate: true,
        })
        .unwrap();
    assert_eq!(receipt.outcome, InsertOutcome::Created);

    let saved = store.get_item(it.id).unwrap().unwrap();
    assert_eq!(saved.title, "My title");
    assert_eq!(saved.notes.as_deref(), Some("why"));
    assert_eq!(saved.extraction_status, ExtractionStatus::Ok);
    assert_eq!(saved.est_minutes, Some(7));
    assert_eq!(saved.byline.as_deref(), Some("Jane"));
    assert_eq!(saved.site.as_deref(), Some("example.com"));
    assert_eq!(saved.word_count, Some(2));
    assert_eq!(
        store.get_content(it.id).unwrap().unwrap().text,
        "zebra stripes"
    );
    assert_eq!(store.search("zebra", 5).unwrap().len(), 1);
    assert!(store.claim_job(now()).unwrap().is_none());
}

#[test]
fn user_length_wins_over_the_extracted_estimate() {
    let (_dir, store) = migrated_store();
    let it = item(Some("https://example.com/a"), Medium::Paper, "T", Some(30));
    store
        .create_item(&NewCapture {
            item: it.clone(),
            content: Some(write("https://example.com/a")),
            recover_duplicate: false,
        })
        .unwrap();
    let saved = store.get_item(it.id).unwrap().unwrap();
    assert_eq!(saved.est_minutes, Some(30));
    assert_eq!(saved.total_minutes, Some(7));
}

#[test]
fn without_content_queues_extraction() {
    let (_dir, store) = migrated_store();
    let it = item(Some("https://example.com/b"), Medium::Article, "T", None);
    store
        .create_item(&NewCapture {
            item: it.clone(),
            content: None,
            recover_duplicate: false,
        })
        .unwrap();
    let saved = store.get_item(it.id).unwrap().unwrap();
    assert_eq!(saved.extraction_status, ExtractionStatus::Pending);
    let job = store.claim_job(now()).unwrap().expect("job");
    assert_eq!(job.item_id, Some(it.id));
}

#[test]
fn content_is_ignored_for_books_and_urlless_items() {
    let (_dir, store) = migrated_store();
    let book = item(None, Medium::Book, "Dune", Some(600));
    store
        .create_item(&NewCapture {
            item: book.clone(),
            content: Some(write("https://example.com/x")),
            recover_duplicate: false,
        })
        .unwrap();
    let saved = store.get_item(book.id).unwrap().unwrap();
    assert_eq!(saved.extraction_status, ExtractionStatus::Pending);
    assert_eq!(saved.est_minutes, Some(600));
    assert!(store.get_content(book.id).unwrap().is_none());
    assert!(store.claim_job(now()).unwrap().is_some());
}

#[test]
fn duplicate_url_returns_the_existing_id_and_writes_nothing() {
    let (_dir, store) = migrated_store();
    let first = item(
        Some("https://example.com/a"),
        Medium::Article,
        "First",
        None,
    );
    store.insert_capture(&first, false).unwrap();
    let second = item(
        Some("https://example.com/a/"),
        Medium::Article,
        "Second",
        None,
    );
    let receipt = store
        .create_item(&NewCapture {
            item: second.clone(),
            content: Some(write("https://example.com/a")),
            recover_duplicate: false,
        })
        .unwrap();
    assert_eq!(receipt.outcome, InsertOutcome::Duplicate(first.id));
    assert!(store.get_item(second.id).unwrap().is_none());
    assert!(store.get_content(first.id).unwrap().is_none());
}

#[test]
fn a_urlless_article_is_rejected_by_the_core() {
    // Item::new refuses it before the store is involved.
    assert!(Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "x".into(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None
        },
        now()
    )
    .is_err());
}
