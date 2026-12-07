//! Offline article opening and durable reading-progress regressions.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{Item, ItemId, ItemState, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_desktop::{DesktopError, DesktopService};
use lestuds_store::{Content, Store};
use tempfile::tempdir;
use time::{Duration, OffsetDateTime};

const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;
const HTML: &str = "<h1>Saved offline</h1><p>The article body.</p>";

struct Fixture {
    _dir: tempfile::TempDir,
    home: std::path::PathBuf,
    service: DesktopService,
    store: Store,
    item: Item,
}

fn fixture(html: &str, body: &str) -> Fixture {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let service = DesktopService::open(&home).unwrap();
    let store = Store::open(&home.join("lestuds.db")).unwrap();
    let section = Section {
        id: SectionId::new(),
        name: "Study".to_owned(),
        kind: SectionKind::Evergreen,
        position: 0,
        is_focus: false,
        colour: None,
    };
    store.insert_section(&section).unwrap();
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.test/offline".to_owned()),
            title: "Saved offline".to_owned(),
            medium: Medium::Article,
            section_id: Some(section.id),
            est_minutes: Some(4),
        },
        NOW,
    )
    .unwrap();
    item.extraction_status = lestuds_core::ExtractionStatus::Ok;
    store.insert_item(&item).unwrap();
    store
        .put_content(
            item.id,
            &Content {
                html: html.to_owned(),
                text: body.to_owned(),
                word_count: u32::try_from(body.split_whitespace().count()).unwrap(),
            },
        )
        .unwrap();
    Fixture {
        _dir: dir,
        home,
        service,
        store,
        item,
    }
}

fn stored(fixture: &Fixture) -> Item {
    fixture.store.get_item(fixture.item.id).unwrap().unwrap()
}

#[test]
fn opening_a_queued_article_starts_reading_without_a_fetch() {
    let fixture = fixture(HTML, "The article body.");

    let snapshot = fixture.service.open_article(fixture.item.id, NOW).unwrap();

    assert_eq!(snapshot.item.state, ItemState::Reading);
    assert_eq!(snapshot.item.last_opened_at, Some(NOW));
    assert_eq!(snapshot.item.started_at, Some(NOW));
    assert_eq!(snapshot.progress, 0.0);
    assert!(snapshot.has_content);
    assert_eq!(snapshot.document.blocks.len(), 2);
    assert_eq!(stored(&fixture).state, ItemState::Reading);
}

#[test]
fn opening_a_reading_article_refreshes_last_opened_only() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();
    let later = NOW + Duration::hours(3);

    let snapshot = fixture
        .service
        .open_article(fixture.item.id, later)
        .unwrap();

    assert_eq!(snapshot.item.state, ItemState::Reading);
    assert_eq!(snapshot.item.last_opened_at, Some(later));
    assert_eq!(snapshot.item.started_at, Some(NOW));
    assert_eq!(stored(&fixture).last_opened_at, Some(later));
}

#[test]
fn open_rejects_missing_inbox_done_archived_and_non_article_items() {
    let fixture = fixture(HTML, "The article body.");
    assert!(matches!(
        fixture.service.open_article(ItemId::new(), NOW),
        Err(DesktopError::ItemNotFound)
    ));

    let store = &fixture.store;
    let inbox = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.test/inbox".to_owned()),
            title: "Inbox article".to_owned(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        NOW,
    )
    .unwrap();
    store.insert_item(&inbox).unwrap();
    assert!(matches!(
        fixture.service.open_article(inbox.id, NOW),
        Err(DesktopError::OpenNotAllowed(ItemState::Inbox))
    ));

    for state in [ItemState::Done, ItemState::Archived] {
        let mut item = fixture.item.clone();
        item.id = ItemId::new();
        item.url = Some(format!("https://example.test/{state:?}"));
        item.state = state;
        store.insert_item(&item).unwrap();
        assert!(matches!(
            fixture.service.open_article(item.id, NOW),
            Err(DesktopError::OpenNotAllowed(
                ItemState::Done | ItemState::Archived
            ))
        ));
    }

    let book = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.test/book".to_owned()),
            title: "A book".to_owned(),
            medium: Medium::Book,
            section_id: None,
            est_minutes: None,
        },
        NOW,
    )
    .unwrap();
    store.insert_item(&book).unwrap();
    assert!(matches!(
        fixture.service.open_article(book.id, NOW),
        Err(DesktopError::UnsupportedMedium(Medium::Book))
    ));
}

#[test]
fn article_without_stored_content_opens_with_an_empty_document() {
    let fixture = fixture("", "The article body.");
    fixture
        .store
        .with_reader(|conn| {
            conn.execute(
                "DELETE FROM item_content WHERE item_id = ?1",
                [fixture.item.id.to_string()],
            )
        })
        .unwrap();

    let snapshot = fixture.service.open_article(fixture.item.id, NOW).unwrap();

    assert!(!snapshot.has_content);
    assert_eq!(snapshot.document.blocks, Vec::new());
    assert_eq!(snapshot.item.state, ItemState::Reading);
}

#[test]
fn closing_before_the_debounce_persists_the_latest_fraction_and_resumes() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();

    {
        let mut recorder = fixture.service.progress_recorder(fixture.item.id);
        recorder.record(0.42).unwrap();
        // The read session closes before its debounce timer can fire; the close
        // path flushes the pending value.
        recorder.close();
        recorder.flush(NOW + Duration::seconds(1)).unwrap();
    }

    let reopened = DesktopService::open(&fixture.home).unwrap();
    let snapshot = reopened
        .open_article(fixture.item.id, NOW + Duration::hours(1))
        .unwrap();

    assert!((snapshot.progress - 0.42).abs() < f64::EPSILON);
    assert_eq!(snapshot.item.state, ItemState::Reading);
    assert_eq!(snapshot.item.last_opened_at, Some(NOW + Duration::hours(1)));
}

#[test]
fn closing_ignores_a_late_record_and_keeps_the_persisted_fraction() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();

    {
        let mut recorder = fixture.service.progress_recorder(fixture.item.id);
        recorder.record(0.80).unwrap();
        recorder.flush(NOW + Duration::seconds(1)).unwrap();
        recorder.close();

        // A debounce callback that fires after close must not move progress
        // backwards, and repeated flushes are idempotent.
        recorder.record(0.30).unwrap();
        recorder.flush(NOW + Duration::seconds(2)).unwrap();
        recorder.flush(NOW + Duration::seconds(3)).unwrap();
    }

    let reopened = DesktopService::open(&fixture.home).unwrap();
    let snapshot = reopened
        .open_article(fixture.item.id, NOW + Duration::hours(1))
        .unwrap();
    assert!((snapshot.progress - 0.80).abs() < f64::EPSILON);
}

#[test]
fn an_older_flush_cannot_overwrite_a_newer_flush() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();
    let mut recorder = fixture.service.progress_recorder(fixture.item.id);

    recorder.record(0.30).unwrap();
    recorder.flush(NOW + Duration::seconds(1)).unwrap();
    recorder.record(0.80).unwrap();
    recorder.flush(NOW + Duration::seconds(2)).unwrap();

    // A stale debounce callback that fires after the newer flush must not write
    // its old value back over the newer one.
    recorder.flush(NOW + Duration::seconds(1)).unwrap();

    let persisted = stored(&fixture).progress;
    assert!((persisted - 0.80).abs() < f64::EPSILON, "{persisted}");
}

#[test]
fn progress_updates_clamp_and_reject_non_finite_values() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();

    fixture
        .service
        .save_progress(fixture.item.id, 1.7, NOW)
        .unwrap();
    assert!((stored(&fixture).progress - 1.0).abs() < f64::EPSILON);

    fixture
        .service
        .save_progress(fixture.item.id, -0.4, NOW)
        .unwrap();
    assert!(stored(&fixture).progress.abs() < f64::EPSILON);

    assert!(matches!(
        fixture
            .service
            .save_progress(fixture.item.id, f64::NAN, NOW),
        Err(DesktopError::InvalidProgress)
    ));
    assert!(matches!(
        fixture
            .service
            .save_progress(fixture.item.id, f64::INFINITY, NOW),
        Err(DesktopError::InvalidProgress)
    ));

    let mut recorder = fixture.service.progress_recorder(fixture.item.id);
    assert!(matches!(
        recorder.record(f64::NEG_INFINITY),
        Err(DesktopError::InvalidProgress)
    ));

    recorder.record(1.7).unwrap();
    recorder.flush(NOW).unwrap();
    assert!((stored(&fixture).progress - 1.0).abs() < f64::EPSILON);

    recorder.record(-0.4).unwrap();
    recorder.flush(NOW + Duration::seconds(1)).unwrap();
    assert!(stored(&fixture).progress.abs() < f64::EPSILON);
}

#[test]
fn progress_writes_preserve_unrelated_edits_and_newer_timestamps() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();
    let later = NOW + Duration::hours(2);

    let mut edited = stored(&fixture);
    edited.title = "Edited title".to_owned();
    edited.notes = Some("Keep these notes".to_owned());
    edited.est_minutes = Some(11);
    edited.priority = 4.5;
    edited.updated_at = later;
    fixture.store.update_item(&edited).unwrap();

    fixture
        .service
        .save_progress(fixture.item.id, 0.55, NOW)
        .unwrap();

    let stored = stored(&fixture);
    assert!((stored.progress - 0.55).abs() < f64::EPSILON);
    assert_eq!(stored.updated_at, later);
    assert_eq!(stored.title, "Edited title");
    assert_eq!(stored.notes.as_deref(), Some("Keep these notes"));
    assert_eq!(stored.est_minutes, Some(11));
    assert_eq!(stored.priority, 4.5);
}

#[test]
fn progress_is_rejected_for_done_and_archived_items() {
    let fixture = fixture(HTML, "The article body.");
    fixture.service.open_article(fixture.item.id, NOW).unwrap();

    for state in [ItemState::Done, ItemState::Archived] {
        let mut item = stored(&fixture);
        item.state = state;
        fixture.store.update_item(&item).unwrap();

        assert!(matches!(
            fixture.service.save_progress(fixture.item.id, 0.5, NOW),
            Err(DesktopError::ProgressNotAllowed(
                ItemState::Done | ItemState::Archived
            ))
        ));
        let mut recorder = fixture.service.progress_recorder(fixture.item.id);
        recorder.record(0.5).unwrap();
        assert!(matches!(
            recorder.flush(NOW),
            Err(DesktopError::ProgressNotAllowed(
                ItemState::Done | ItemState::Archived
            ))
        ));
    }
}

#[test]
fn stored_content_is_the_only_source_needed_to_open_an_article() {
    let fixture = fixture(HTML, "The article body.");
    let snapshot = fixture.service.open_article(fixture.item.id, NOW).unwrap();

    // No server is created or contacted here: opening the reader reads only the
    // stored HTML/text from the shared database.
    assert!(snapshot.has_content);
    assert_eq!(snapshot.document.blocks.len(), 2);
    assert!(fixture
        .store
        .get_content(fixture.item.id)
        .unwrap()
        .is_some());
}
