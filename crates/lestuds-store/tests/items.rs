//! Integration tests for item persistence, filtering, keyset pagination and
//! lane ordering.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::{
    ExtractionStatus, Item, ItemId, ItemState, Medium, Section, SectionId, SectionKind, UuidGen,
};
use lestuds_store::{InsertOutcome, ItemFilter, MetadataPatch, Store, StoreError};
use rusqlite::Connection;
use time::OffsetDateTime;

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

fn ts(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).expect("timestamp")
}

/// Insert a section so that items can reference it (foreign keys are ON).
fn insert_section(store: &Store, id: SectionId, name: &str, position: i32) {
    let section = Section {
        id,
        name: name.to_string(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
    };
    store.insert_section(&section).expect("insert section");
}

/// Build a manual inbox item with the given id and `updated_at`; every other
/// field takes a benign default that tests override as needed.
fn make_item(id: ItemId, updated_at: OffsetDateTime) -> Item {
    Item {
        id,
        url: None,
        title: format!("item-{id}"),
        byline: None,
        site: None,
        medium: Medium::Project,
        section_id: None,
        est_minutes: None,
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
        added_at: updated_at,
        last_opened_at: None,
        started_at: None,
        finished_at: None,
        updated_at,
    }
}

#[test]
fn duplicate_url_key_returns_existing_id() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    let mut first = make_item(ItemId::new(), now);
    first.url = Some("https://example.com/articles/one".to_string());
    first.medium = Medium::Article;

    assert_eq!(
        store.insert_item(&first).expect("first"),
        InsertOutcome::Created
    );

    // A tracking-parameter variant canonicalizes to the same key and collides.
    let mut second = make_item(ItemId::new(), now);
    second.url = Some("https://example.com/articles/one?utm_source=twitter&fbclid=abc".to_string());
    second.medium = Medium::Article;

    assert_eq!(
        store.insert_item(&second).expect("duplicate"),
        InsertOutcome::Duplicate(first.id)
    );

    // Only one row was ever written.
    let listed = store.list_items(&ItemFilter::default()).expect("list");
    assert_eq!(listed.items.len(), 1);
}

#[test]
fn named_capture_creates_the_section_only_after_a_successful_insert() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    let mut item = make_item(ItemId::new(), now);
    item.url = Some("https://example.com/named".to_string());
    item.medium = Medium::Article;
    let (outcome, section) = store
        .insert_capture_in_named_section(&item, "Named", false, &UuidGen, now)
        .expect("named capture");
    assert_eq!(outcome, InsertOutcome::Created);
    let section = section.expect("created section");
    assert_eq!(section.name, "Named");
    let saved = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(saved.section_id, Some(section.id));
    assert_eq!(saved.state, ItemState::Queued);

    let mut duplicate = make_item(ItemId::new(), now);
    duplicate.url = Some("https://example.com/named?utm_source=mail".to_string());
    duplicate.medium = Medium::Article;
    let (outcome, section) = store
        .insert_capture_in_named_section(&duplicate, "Never", true, &UuidGen, now)
        .expect("duplicate");
    assert_eq!(outcome, InsertOutcome::Duplicate(item.id));
    assert!(section.is_none());
    let sections = store.list_sections().expect("sections");
    assert_eq!(sections.len(), 1, "a duplicate creates no section");
    assert_eq!(sections[0].name, "Named");

    let mut invalid = make_item(ItemId::new(), now);
    invalid.url = Some("not a url".to_string());
    invalid.medium = Medium::Article;
    let error = store
        .insert_capture_in_named_section(&invalid, "Also Never", false, &UuidGen, now)
        .expect_err("invalid url");
    assert!(matches!(error, StoreError::InvalidUrl(_)));
    assert_eq!(
        store.list_sections().expect("sections").len(),
        1,
        "an invalid URL creates no section"
    );
}

#[test]
fn insert_persists_canonical_url() {
    let (_dir, store) = migrated_store();
    let mut item = make_item(ItemId::new(), ts(1_700_000_000));
    item.url = Some("https://EXAMPLE.com/post?utm_source=mail#section".to_string());
    store.insert_item(&item).expect("insert");
    let saved = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(saved.url.as_deref(), Some("https://example.com/post"));
}

#[test]
fn section_is_absent_if_and_only_if_item_is_inbox() {
    let (_dir, store) = migrated_store();
    let section = SectionId::new();
    insert_section(&store, section, "Lane", 0);
    let mut item = make_item(ItemId::new(), ts(1_700_000_000));
    item.section_id = Some(section);
    assert!(matches!(
        store.insert_item(&item),
        Err(StoreError::Sqlite(_))
    ));

    item.section_id = None;
    item.state = ItemState::Queued;
    assert!(matches!(
        store.insert_item(&item),
        Err(StoreError::Sqlite(_))
    ));

    item.state = ItemState::Inbox;
    store.insert_item(&item).expect("valid inbox item");
    item.section_id = Some(section);
    assert!(matches!(
        store.update_item(&item),
        Err(StoreError::Sqlite(_))
    ));
}

#[test]
fn update_of_missing_item_leaves_no_fts_row() {
    let (_dir, store) = migrated_store();
    let item = make_item(ItemId::new(), ts(1_700_000_000));
    let result = store.update_item(&item);
    let rows: i64 = store
        .with_reader(|conn| conn.query_row("SELECT count(*) FROM item_fts", [], |row| row.get(0)))
        .expect("query FTS");
    assert_eq!(rows, 0);
    assert!(matches!(result, Err(StoreError::NotFound)));
}

#[test]
fn manual_items_without_url_never_collide() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    let a = make_item(ItemId::new(), now);
    let b = make_item(ItemId::new(), now);

    assert_eq!(store.insert_item(&a).expect("a"), InsertOutcome::Created);
    assert_eq!(store.insert_item(&b).expect("b"), InsertOutcome::Created);
}

#[test]
fn malformed_url_is_rejected() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    let mut it = make_item(ItemId::new(), now);
    it.url = Some("not a url".to_string());
    it.medium = Medium::Article;

    let err = store.insert_item(&it).expect_err("malformed url");
    assert!(matches!(err, StoreError::InvalidUrl(_)));
}

#[test]
fn list_orders_by_updated_at_desc_and_pages_with_cursor() {
    let (_dir, store) = migrated_store();

    let mut items = Vec::new();
    for i in 0..5 {
        let it = make_item(ItemId::new(), ts(1_700_000_000 + i));
        store.insert_item(&it).expect("insert");
        items.push(it);
    }

    let page1 = store
        .list_items(&ItemFilter {
            limit: 2,
            ..ItemFilter::default()
        })
        .expect("page1");
    assert_eq!(page1.items.len(), 2);
    assert_eq!(page1.items[0].id, items[4].id);
    assert_eq!(page1.items[1].id, items[3].id);
    assert!(page1.next.is_some());

    let page2 = store
        .list_items(&ItemFilter {
            limit: 2,
            cursor: page1.next,
            ..ItemFilter::default()
        })
        .expect("page2");
    assert_eq!(page2.items.len(), 2);
    assert_eq!(page2.items[0].id, items[2].id);
    assert_eq!(page2.items[1].id, items[1].id);
    assert!(page2.next.is_some());

    let page3 = store
        .list_items(&ItemFilter {
            limit: 2,
            cursor: page2.next,
            ..ItemFilter::default()
        })
        .expect("page3");
    assert_eq!(page3.items.len(), 1);
    assert_eq!(page3.items[0].id, items[0].id);
    assert!(page3.next.is_none());
}

#[test]
fn pagination_combines_with_filters() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);

    let mut queued = Vec::new();
    for i in 0..4 {
        let mut it = make_item(ItemId::new(), ts(1_700_000_000 + i));
        it.section_id = Some(sec);
        it.state = ItemState::Queued;
        store.insert_item(&it).expect("insert");
        queued.push(it);
    }
    // A newer inbox item that the `state` filter must exclude.
    let inbox = make_item(ItemId::new(), ts(1_700_000_100));
    store.insert_item(&inbox).expect("insert");

    let base = ItemFilter {
        state: Some(ItemState::Queued),
        limit: 2,
        ..ItemFilter::default()
    };

    let page1 = store.list_items(&base).expect("page1");
    assert_eq!(page1.items.len(), 2);
    assert_eq!(page1.items[0].id, queued[3].id);
    assert_eq!(page1.items[1].id, queued[2].id);
    assert!(page1.next.is_some());

    // Cursor + state filter combined: this is where a cursor clause that used
    // explicit `?N` placeholders would collide with the filter's `?`.
    let page2 = store
        .list_items(&ItemFilter {
            cursor: page1.next,
            ..base
        })
        .expect("page2");
    assert_eq!(page2.items.len(), 2);
    assert_eq!(page2.items[0].id, queued[1].id);
    assert_eq!(page2.items[1].id, queued[0].id);
    assert!(page2.next.is_none());
}

#[test]
fn list_filters_by_state_and_section() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let sec_a = SectionId::new();
    let sec_b = SectionId::new();
    insert_section(&store, sec_a, "Alpha", 0);
    insert_section(&store, sec_b, "Beta", 1);

    let mut a_queued = make_item(ItemId::new(), now);
    a_queued.section_id = Some(sec_a);
    a_queued.state = ItemState::Queued;

    let mut a_reading = make_item(ItemId::new(), now);
    a_reading.section_id = Some(sec_a);
    a_reading.state = ItemState::Reading;

    let mut b_queued = make_item(ItemId::new(), now);
    b_queued.section_id = Some(sec_b);
    b_queued.state = ItemState::Queued;

    let inbox = make_item(ItemId::new(), now);

    for it in [&a_queued, &a_reading, &b_queued, &inbox] {
        store.insert_item(it).expect("insert");
    }

    let queued = store
        .list_items(&ItemFilter {
            state: Some(ItemState::Queued),
            ..ItemFilter::default()
        })
        .expect("queued");
    assert_eq!(queued.items.len(), 2);

    let in_sec_a = store
        .list_items(&ItemFilter {
            section: Some(sec_a),
            ..ItemFilter::default()
        })
        .expect("sec_a");
    assert_eq!(in_sec_a.items.len(), 2);

    let both = store
        .list_items(&ItemFilter {
            state: Some(ItemState::Queued),
            section: Some(sec_a),
            ..ItemFilter::default()
        })
        .expect("both");
    assert_eq!(both.items.len(), 1);
    assert_eq!(both.items[0].id, a_queued.id);
}

#[test]
fn since_returns_only_newer_items() {
    let (_dir, store) = migrated_store();

    for i in 0..3 {
        let it = make_item(ItemId::new(), ts(1_700_000_000 + i));
        store.insert_item(&it).expect("insert");
    }

    let page = store
        .list_items(&ItemFilter {
            since: Some(ts(1_700_000_001)),
            ..ItemFilter::default()
        })
        .expect("since");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].updated_at, ts(1_700_000_002));
}

#[test]
fn lane_items_orders_reading_first_then_priority() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let mut q2 = make_item(ItemId::new(), base);
    q2.section_id = Some(sec);
    q2.state = ItemState::Queued;
    q2.priority = 2.0;

    let mut r10 = make_item(ItemId::new(), base);
    r10.section_id = Some(sec);
    r10.state = ItemState::Reading;
    r10.last_opened_at = Some(ts(1_700_000_000));

    let mut q1 = make_item(ItemId::new(), base);
    q1.section_id = Some(sec);
    q1.state = ItemState::Queued;
    q1.priority = 1.0;

    let mut r11 = make_item(ItemId::new(), base);
    r11.section_id = Some(sec);
    r11.state = ItemState::Reading;
    r11.last_opened_at = Some(ts(1_700_003_600));

    for it in [&q2, &r10, &q1, &r11] {
        store.insert_item(it).expect("insert");
    }

    let lane = store.lane_items(sec).expect("lane");
    let ids: Vec<ItemId> = lane.iter().map(|i| i.id).collect();
    assert_eq!(ids, [r11.id, r10.id, q1.id, q2.id]);
}

#[test]
fn lane_items_orders_known_estimates_before_unknown() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let mut unknown_high = make_item(ItemId::new(), base);
    unknown_high.section_id = Some(sec);
    unknown_high.state = ItemState::Queued;
    unknown_high.est_minutes = None;
    unknown_high.priority = 0.5;

    let mut known_low = make_item(ItemId::new(), base);
    known_low.section_id = Some(sec);
    known_low.state = ItemState::Queued;
    known_low.est_minutes = Some(10);
    known_low.priority = 5.0;

    let mut known_high = make_item(ItemId::new(), base);
    known_high.section_id = Some(sec);
    known_high.state = ItemState::Queued;
    known_high.est_minutes = Some(20);
    known_high.priority = 7.0;

    for it in [&unknown_high, &known_low, &known_high] {
        store.insert_item(it).expect("insert");
    }

    let lane = store.lane_items(sec).expect("lane");
    let ids: Vec<ItemId> = lane.iter().map(|i| i.id).collect();
    assert_eq!(ids, [known_low.id, known_high.id, unknown_high.id]);
}

#[test]
fn renumber_lane_rewrites_priorities_in_lane_order() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let mut q1 = make_item(ItemId::new(), base);
    q1.section_id = Some(sec);
    q1.state = ItemState::Queued;
    q1.priority = 1.0;

    let mut q2 = make_item(ItemId::new(), base);
    q2.section_id = Some(sec);
    q2.state = ItemState::Queued;
    q2.priority = 1.0 + f64::EPSILON;

    let mut q3 = make_item(ItemId::new(), base);
    q3.section_id = Some(sec);
    q3.state = ItemState::Queued;
    q3.priority = 2.0f64.mul_add(f64::EPSILON, 1.0);

    let mut reading = make_item(ItemId::new(), base);
    reading.section_id = Some(sec);
    reading.state = ItemState::Reading;
    reading.priority = 7.5;
    reading.last_opened_at = Some(base);

    for it in [&q1, &q2, &q3, &reading] {
        store.insert_item(it).expect("insert");
    }

    store.renumber_lane(sec).expect("renumber");

    assert_eq!(
        store.get_item(q1.id).expect("q1").expect("q1").priority,
        1.0
    );
    assert_eq!(
        store.get_item(q2.id).expect("q2").expect("q2").priority,
        2.0
    );
    assert_eq!(
        store.get_item(q3.id).expect("q3").expect("q3").priority,
        3.0
    );
    assert_eq!(
        store.get_item(reading.id).expect("r").expect("r").priority,
        7.5
    );
}

#[test]
fn complete_item_sets_done_and_preserves_unrelated_columns() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let later = ts(1_700_003_600);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    item.est_minutes = Some(9);
    item.priority = 2.5;
    store.insert_item(&item).expect("insert");

    let mut edited = store.get_item(item.id).expect("get").expect("item");
    edited.title = "edited title".to_string();
    edited.notes = Some("keep these notes".to_string());
    edited.est_minutes = Some(4);
    edited.priority = 7.25;
    edited.updated_at = later;
    store.update_item(&edited).expect("update");

    store.complete_item(item.id, base).expect("complete");

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Done);
    assert_eq!(stored.finished_at, Some(base));
    assert_eq!(stored.updated_at, later);
    assert_eq!(stored.title, "edited title");
    assert_eq!(stored.notes.as_deref(), Some("keep these notes"));
    assert_eq!(stored.est_minutes, Some(4));
    assert_eq!(stored.priority, 7.25);
}

#[test]
fn complete_item_accepts_a_reading_item_and_keeps_reading_timestamps() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let started = ts(1_700_000_000);
    let opened = ts(1_700_000_600);
    let finished = ts(1_700_001_200);

    let mut item = make_item(ItemId::new(), started);
    item.section_id = Some(sec);
    item.state = ItemState::Reading;
    item.started_at = Some(started);
    item.last_opened_at = Some(opened);
    item.progress = 0.4;
    store.insert_item(&item).expect("insert");

    store.complete_item(item.id, finished).expect("complete");

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Done);
    assert_eq!(stored.finished_at, Some(finished));
    assert_eq!(stored.started_at, Some(started));
    assert_eq!(stored.last_opened_at, Some(opened));
    assert_eq!(stored.progress, 0.4);
    assert_eq!(stored.updated_at, finished);
}

#[test]
fn complete_item_rejects_unknown_and_illegal_items() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let unknown = ItemId::new();
    assert!(matches!(
        store.complete_item(unknown, base),
        Err(StoreError::NotFound)
    ));

    let inbox = make_item(ItemId::new(), base);
    store.insert_item(&inbox).expect("insert inbox");
    assert!(matches!(
        store.complete_item(inbox.id, base),
        Err(StoreError::Transition(_))
    ));

    let mut done = make_item(ItemId::new(), base);
    done.state = ItemState::Done;
    done.section_id = Some(sec);
    store.insert_item(&done).expect("insert done");
    assert!(matches!(
        store.complete_item(done.id, base),
        Err(StoreError::Transition(_))
    ));
}

#[test]
fn snooze_item_sets_until_and_preserves_unrelated_columns() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let later = ts(1_700_003_600);
    let until = ts(1_700_007_200);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    item.est_minutes = Some(9);
    item.priority = 2.5;
    store.insert_item(&item).expect("insert");

    let mut edited = store.get_item(item.id).expect("get").expect("item");
    edited.title = "edited snooze title".to_string();
    edited.notes = Some("keep these notes".to_string());
    edited.priority = 6.5;
    edited.updated_at = later;
    store.update_item(&edited).expect("update");

    store.snooze_item(item.id, until, base).expect("snooze");

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Queued);
    assert_eq!(stored.snoozed_until, Some(until));
    assert_eq!(stored.updated_at, later);
    assert_eq!(stored.title, "edited snooze title");
    assert_eq!(stored.notes.as_deref(), Some("keep these notes"));
    assert_eq!(stored.priority, 6.5);
}

#[test]
fn snooze_item_rejects_unknown_and_illegal_items() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let until = ts(1_700_007_200);

    let unknown = ItemId::new();
    assert!(matches!(
        store.snooze_item(unknown, until, base),
        Err(StoreError::NotFound)
    ));

    let inbox = make_item(ItemId::new(), base);
    store.insert_item(&inbox).expect("insert inbox");
    assert!(matches!(
        store.snooze_item(inbox.id, until, base),
        Err(StoreError::SnoozeNotAllowed(ItemState::Inbox))
    ));

    let mut done = make_item(ItemId::new(), base);
    done.state = ItemState::Done;
    done.section_id = Some(sec);
    store.insert_item(&done).expect("insert done");
    assert!(matches!(
        store.snooze_item(done.id, until, base),
        Err(StoreError::SnoozeNotAllowed(ItemState::Done))
    ));
}

#[test]
fn non_inbox_item_without_section_is_rejected() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    let mut it = make_item(ItemId::new(), now);
    it.state = ItemState::Queued;
    it.section_id = None;

    let err = store.insert_item(&it).expect_err("queued without section");
    assert!(matches!(err, StoreError::Sqlite(_)));
}

#[test]
fn update_item_keeps_fts_title_in_sync() {
    let (dir, store) = migrated_store();
    let path = dir.path().join("t.db");

    let mut it = make_item(ItemId::new(), ts(1_700_000_000));
    store.insert_item(&it).expect("insert");

    // Simulate content extraction having already happened (Task 10): an FTS
    // row exists for this item carrying the old title.
    {
        let conn = Connection::open(&path).expect("external connection");
        conn.execute(
            "INSERT INTO item_fts (item_id, title, body) VALUES (?1, ?2, ?3)",
            rusqlite::params![it.id.to_string(), "old title", "some body"],
        )
        .expect("fts insert");
    }

    it.title = "new title".to_string();
    it.updated_at = ts(1_700_000_100);
    store.update_item(&it).expect("update");

    let title: String = store
        .with_reader(|conn| conn.query_row("SELECT title FROM item_fts", [], |r| r.get(0)))
        .expect("fts read");
    assert_eq!(title, "new title");
}

#[test]
fn malformed_stored_timestamp_is_rejected_not_panicked() {
    let (dir, store) = migrated_store();
    let path = dir.path().join("t.db");

    let it = make_item(ItemId::new(), ts(1_700_000_000));
    store.insert_item(&it).expect("insert");

    // `updated_at` has no CHECK constraint, so corrupting it is possible and
    // must surface as an error rather than a panic when the row is decoded.
    {
        let conn = Connection::open(&path).expect("external connection");
        conn.execute(
            "UPDATE items SET updated_at = 'not-a-time' WHERE id = ?1",
            [it.id.to_string()],
        )
        .expect("corrupt updated_at");
    }

    let err = store.get_item(it.id).expect_err("malformed timestamp");
    assert!(matches!(err, StoreError::Sqlite(_)));
}

#[test]
fn open_item_promotes_queued_to_reading_and_preserves_edits() {
    let (dir, store) = migrated_store();
    let other = Store::open(&dir.path().join("t.db")).expect("second handle");
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let opened = ts(1_700_000_600);
    let later = ts(1_700_003_600);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");

    let mut edited = other.get_item(item.id).expect("get").expect("item");
    edited.title = "edited title".to_string();
    edited.notes = Some("keep these notes".to_string());
    edited.est_minutes = Some(4);
    edited.priority = 6.25;
    edited.updated_at = later;
    other.update_item(&edited).expect("update");

    let opened_item = store.open_item(item.id, opened).expect("open");

    assert_eq!(opened_item.state, ItemState::Reading);
    assert_eq!(opened_item.last_opened_at, Some(opened));
    assert_eq!(opened_item.started_at, Some(opened));
    assert_eq!(opened_item.updated_at, later);

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Reading);
    assert_eq!(stored.last_opened_at, Some(opened));
    assert_eq!(stored.title, "edited title");
    assert_eq!(stored.notes.as_deref(), Some("keep these notes"));
    assert_eq!(stored.est_minutes, Some(4));
    assert_eq!(stored.priority, 6.25);
    assert_eq!(stored.updated_at, later);
}

#[test]
fn open_item_refreshes_a_reading_item_without_resetting_started_at() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let started = ts(1_700_000_000);
    let first_open = ts(1_700_000_600);
    let reopened = ts(1_700_003_600);

    let mut item = make_item(ItemId::new(), started);
    item.section_id = Some(sec);
    item.state = ItemState::Reading;
    item.started_at = Some(started);
    item.last_opened_at = Some(first_open);
    item.progress = 0.4;
    store.insert_item(&item).expect("insert");

    let opened = store.open_item(item.id, reopened).expect("reopen");

    assert_eq!(opened.state, ItemState::Reading);
    assert_eq!(opened.last_opened_at, Some(reopened));
    assert_eq!(opened.started_at, Some(started));
    assert_eq!(opened.progress, 0.4);
    assert_eq!(opened.updated_at, reopened);
}

#[test]
fn open_item_does_not_move_last_opened_at_backwards() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let started = ts(1_700_000_000);
    let opened = ts(1_700_000_600);
    let earlier = ts(1_700_000_300);

    let mut item = make_item(ItemId::new(), started);
    item.section_id = Some(sec);
    item.state = ItemState::Reading;
    item.started_at = Some(started);
    item.last_opened_at = Some(opened);
    item.updated_at = opened;
    store.insert_item(&item).expect("insert");

    let result = store.open_item(item.id, earlier).expect("open");

    assert_eq!(result.state, ItemState::Reading);
    assert_eq!(result.last_opened_at, Some(opened));
    assert_eq!(result.updated_at, opened);

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.last_opened_at, Some(opened));
    assert_eq!(stored.updated_at, opened);
}

#[test]
fn open_item_rejects_unknown_and_unopenable_states() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    assert!(matches!(
        store.open_item(ItemId::new(), base),
        Err(StoreError::NotFound)
    ));

    let inbox = make_item(ItemId::new(), base);
    store.insert_item(&inbox).expect("insert inbox");
    assert!(matches!(
        store.open_item(inbox.id, base),
        Err(StoreError::OpenNotAllowed(ItemState::Inbox))
    ));

    for state in [ItemState::Done, ItemState::Archived] {
        let mut item = make_item(ItemId::new(), base);
        item.section_id = Some(sec);
        item.state = state;
        store.insert_item(&item).expect("insert");
        assert!(matches!(
            store.open_item(item.id, base),
            Err(StoreError::OpenNotAllowed(
                ItemState::Done | ItemState::Archived
            ))
        ));
    }
}

#[test]
fn set_progress_writes_only_progress_and_preserves_newer_timestamps() {
    let (dir, store) = migrated_store();
    let other = Store::open(&dir.path().join("t.db")).expect("second handle");
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let later = ts(1_700_003_600);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Reading;
    store.insert_item(&item).expect("insert");

    let mut edited = other.get_item(item.id).expect("get").expect("item");
    edited.title = "edited title".to_string();
    edited.notes = Some("keep these notes".to_string());
    edited.est_minutes = Some(8);
    edited.priority = 3.5;
    edited.updated_at = later;
    other.update_item(&edited).expect("update");

    store
        .set_progress(item.id, 0.35, base)
        .expect("set progress");

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert!((stored.progress - 0.35).abs() < f64::EPSILON);
    assert_eq!(stored.updated_at, later);
    assert_eq!(stored.title, "edited title");
    assert_eq!(stored.notes.as_deref(), Some("keep these notes"));
    assert_eq!(stored.est_minutes, Some(8));
    assert_eq!(stored.priority, 3.5);
    assert_eq!(stored.state, ItemState::Reading);
}

#[test]
fn set_progress_clamps_and_rejects_non_finite_values() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Reading;
    store.insert_item(&item).expect("insert");

    store.set_progress(item.id, 9.5, base).expect("clamp high");
    assert!(
        (store
            .get_item(item.id)
            .expect("get")
            .expect("item")
            .progress
            - 1.0)
            .abs()
            < f64::EPSILON
    );

    store.set_progress(item.id, -9.5, base).expect("clamp low");
    assert!(
        store
            .get_item(item.id)
            .expect("get")
            .expect("item")
            .progress
            .abs()
            < f64::EPSILON
    );

    let before = store
        .get_item(item.id)
        .expect("get")
        .expect("item")
        .progress;
    assert!(matches!(
        store.set_progress(item.id, f64::NAN, base),
        Err(StoreError::InvalidProgress)
    ));
    assert!(matches!(
        store.set_progress(item.id, f64::INFINITY, base),
        Err(StoreError::InvalidProgress)
    ));
    assert_eq!(
        store
            .get_item(item.id)
            .expect("get")
            .expect("item")
            .progress,
        before
    );
}

#[test]
fn resolve_item_id_accepts_full_and_unambiguous_prefixes() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let id: ItemId = "aaaaaaaa-aaaa-4aaa-8aaa-000000000001".parse().expect("id");
    let mut item = make_item(id, now);
    item.medium = Medium::Book;
    store.insert_item(&item).expect("insert");

    assert_eq!(store.resolve_item_id(&id.to_string()).expect("full"), id);
    assert_eq!(store.resolve_item_id("aaaaaaaa").expect("prefix"), id);
    assert!(matches!(
        store.resolve_item_id("bbbbbbbb"),
        Err(StoreError::NotFound)
    ));
    assert!(matches!(
        store.resolve_item_id("not-a-uuid"),
        Err(StoreError::InvalidItemId)
    ));
}

#[test]
fn resolve_item_id_rejects_ambiguous_prefixes() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    for raw in [
        "bbbbbbbb-bbbb-4bbb-8bbb-000000000001",
        "bbbbbbbb-bbbb-4bbb-8bbb-000000000002",
    ] {
        let id: ItemId = raw.parse().expect("id");
        let mut item = make_item(id, now);
        item.medium = Medium::Book;
        store.insert_item(&item).expect("insert");
    }

    assert!(matches!(
        store.resolve_item_id("bbbbbbbb"),
        Err(StoreError::AmbiguousItemId)
    ));
}

#[test]
fn set_progress_rejects_unknown_non_reading_items() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    assert!(matches!(
        store.set_progress(ItemId::new(), 0.5, base),
        Err(StoreError::NotFound)
    ));

    for state in [
        ItemState::Inbox,
        ItemState::Queued,
        ItemState::Done,
        ItemState::Archived,
    ] {
        let mut item = make_item(ItemId::new(), base);
        if state == ItemState::Inbox {
            item.section_id = None;
        } else {
            item.section_id = Some(sec);
        }
        item.state = state;
        if state == ItemState::Queued {
            // A queued item is a legal stored row but not a reading session.
            item.section_id = Some(sec);
        }
        store.insert_item(&item).expect("insert");
        assert!(matches!(
            store.set_progress(item.id, 0.5, base),
            Err(StoreError::ProgressNotAllowed(_))
        ));
    }
}

#[test]
fn update_metadata_writes_only_provided_columns_and_syncs_fts() {
    let (dir, store) = migrated_store();
    let path = dir.path().join("t.db");
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let later = ts(1_700_000_100);

    let mut item = make_item(ItemId::new(), base);
    item.title = "old title".to_string();
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    item.priority = 2.0;
    item.est_minutes = Some(30);
    item.notes = Some("old notes".to_string());
    store.insert_item(&item).expect("insert");

    let updated = store
        .update_metadata(
            item.id,
            &MetadataPatch {
                title: Some("new title".to_string()),
                priority: Some(5.5),
                est_minutes: Some(None),
                notes: Some(Some("new notes".to_string())),
            },
            later,
        )
        .expect("update metadata");

    assert_eq!(updated.title, "new title");
    assert_eq!(updated.priority, 5.5);
    assert_eq!(updated.est_minutes, None);
    assert_eq!(updated.notes.as_deref(), Some("new notes"));
    // Unrelated columns keep their values.
    assert_eq!(updated.state, ItemState::Queued);
    assert_eq!(updated.section_id, Some(sec));
    assert_eq!(updated.updated_at, later);

    let fts_title: String = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT title FROM item_fts WHERE item_id = ?1",
                [item.id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("fts title");
    assert_eq!(fts_title, "new title");

    // The on-disk database also serves a fresh handle opened after the update.
    let reread = Store::open(&path).expect("reopen");
    let stored = reread.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.title, "new title");
}

#[test]
fn update_metadata_preserves_concurrent_edits_and_a_newer_timestamp() {
    let (dir, store) = migrated_store();
    let path = dir.path().join("t.db");
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let newer = ts(1_700_003_600);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    item.priority = 3.0;
    store.insert_item(&item).expect("insert");

    // Another handle completes the item between the metadata read and write.
    // `update_metadata` must not restore the old row wholesale.
    let second = Store::open(&path).expect("second handle");
    second.complete_item(item.id, newer).expect("complete");

    let updated = store
        .update_metadata(
            item.id,
            &MetadataPatch {
                title: Some("edited concurrently".to_string()),
                ..MetadataPatch::default()
            },
            base,
        )
        .expect("update metadata");

    assert_eq!(updated.title, "edited concurrently");
    assert_eq!(updated.state, ItemState::Done);
    assert_eq!(updated.finished_at, Some(newer));
    assert_eq!(updated.priority, 3.0);
    assert_eq!(updated.updated_at, newer);
}

#[test]
fn update_metadata_rejects_missing_items_and_non_finite_priorities() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);

    assert!(matches!(
        store.update_metadata(ItemId::new(), &MetadataPatch::default(), now),
        Err(StoreError::NotFound)
    ));

    let item = make_item(ItemId::new(), now);
    store.insert_item(&item).expect("insert");
    assert!(matches!(
        store.update_metadata(
            item.id,
            &MetadataPatch {
                priority: Some(f64::NAN),
                ..MetadataPatch::default()
            },
            now,
        ),
        Err(StoreError::InvalidPriority)
    ));

    // An empty patch is a read-only no-op: it neither moves `updated_at` nor
    // requires an FTS row update.
    let updated = store
        .update_metadata(item.id, &MetadataPatch::default(), ts(1_700_003_600))
        .expect("empty patch");
    assert_eq!(updated.updated_at, now);
    assert_eq!(updated.title, item.title);
}

#[test]
fn update_metadata_does_not_touch_state_columns() {
    let (dir, store) = migrated_store();
    let path = dir.path().join("t.db");
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");

    // A full-row update would include `state` in its SET list and abort here,
    // even when the value is unchanged. The narrow metadata write must not.
    let conn = Connection::open(&path).expect("trigger connection");
    conn.execute_batch(
        "CREATE TRIGGER reject_state_update BEFORE UPDATE OF state ON items \
         BEGIN SELECT RAISE(ABORT, 'state touched'); END;",
    )
    .expect("create trigger");
    drop(conn);

    let updated = store
        .update_metadata(
            item.id,
            &MetadataPatch {
                title: Some("trigger-safe title".to_string()),
                priority: Some(4.0),
                est_minutes: Some(Some(12)),
                notes: Some(Some("trigger-safe notes".to_string())),
            },
            ts(1_700_000_100),
        )
        .expect("metadata update must not touch state");

    assert_eq!(updated.title, "trigger-safe title");
    assert_eq!(updated.priority, 4.0);
    assert_eq!(updated.est_minutes, Some(12));
    assert_eq!(updated.notes.as_deref(), Some("trigger-safe notes"));
    assert_eq!(updated.state, ItemState::Queued);
}
