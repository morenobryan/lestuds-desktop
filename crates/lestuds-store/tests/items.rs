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
use lestuds_store::{
    InsertOutcome, ItemFilter, MetadataPatch, MoveDirection, MoveOutcome, Store, StoreError,
};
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
        colour: None,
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
            "UPDATE item_fts SET title = ?2, body = ?3 \
             WHERE rowid = (SELECT key FROM item_fts_map WHERE item_id = ?1)",
            rusqlite::params![it.id.to_string(), "old title", "some body"],
        )
        .expect("fts update");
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
                "SELECT title FROM item_fts \
                 WHERE rowid = (SELECT key FROM item_fts_map WHERE item_id = ?1)",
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

/// Insert a queued item into `section` at `priority` and return its id.
fn queued_item(
    store: &Store,
    section: SectionId,
    priority: f64,
    updated_at: OffsetDateTime,
) -> ItemId {
    let mut item = make_item(ItemId::new(), updated_at);
    item.section_id = Some(section);
    item.state = ItemState::Queued;
    item.priority = priority;
    store.insert_item(&item).expect("insert");
    item.id
}

/// The lane's item ids in the order the bench shows them.
fn lane_order(store: &Store, section: SectionId) -> Vec<ItemId> {
    store
        .lane_items(section)
        .expect("lane")
        .into_iter()
        .map(|item| item.id)
        .collect()
}

/// Insert a queued item with a known estimate and return its id.
fn queued_estimated_item(
    store: &Store,
    section: SectionId,
    priority: f64,
    est_minutes: u32,
    updated_at: OffsetDateTime,
) -> ItemId {
    let mut item = make_item(ItemId::new(), updated_at);
    item.section_id = Some(section);
    item.state = ItemState::Queued;
    item.priority = priority;
    item.est_minutes = Some(est_minutes);
    store.insert_item(&item).expect("insert");
    item.id
}

fn read_item(store: &Store, id: ItemId) -> Item {
    store.get_item(id).expect("get").expect("item")
}

#[test]
fn move_item_moves_a_queued_item_down_then_up() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let first = queued_item(&store, sec, 1.0, base);
    let second = queued_item(&store, sec, 2.0, base);
    let third = queued_item(&store, sec, 3.0, base);
    assert_eq!(lane_order(&store, sec), [first, second, third]);
    let original_updated_at = read_item(&store, first).updated_at;

    assert_eq!(
        store.move_item(first, MoveDirection::Down).expect("down"),
        MoveOutcome::Moved
    );
    assert_eq!(lane_order(&store, sec), [second, first, third]);
    // The new priority lands strictly between the new neighbours; no renumber.
    let moved = read_item(&store, first).priority;
    assert!(moved > 2.0 && moved < 3.0);

    assert_eq!(
        store.move_item(first, MoveDirection::Up).expect("up"),
        MoveOutcome::Moved
    );
    assert_eq!(lane_order(&store, sec), [first, second, third]);
    // Moving to the head of the lane steps below the new neighbour.
    assert!(read_item(&store, first).priority < 2.0);

    // Reordering is a position-only write: no request instant exists, so
    // `updated_at` must not move and re-sort "recently updated" views.
    assert_eq!(read_item(&store, first).updated_at, original_updated_at);
}

#[test]
fn move_item_at_lane_edges_is_a_noop() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let first = queued_item(&store, sec, 1.0, base);
    let second = queued_item(&store, sec, 2.0, base);
    let before = [
        (first, read_item(&store, first).priority),
        (second, read_item(&store, second).priority),
    ];
    let updated_at = read_item(&store, first).updated_at;

    assert_eq!(
        store.move_item(first, MoveDirection::Up).expect("head up"),
        MoveOutcome::AtLaneEdge
    );
    assert_eq!(
        store
            .move_item(second, MoveDirection::Down)
            .expect("tail down"),
        MoveOutcome::AtLaneEdge
    );

    assert_eq!(lane_order(&store, sec), [first, second]);
    let after = [
        (first, read_item(&store, first).priority),
        (second, read_item(&store, second).priority),
    ];
    assert_eq!(before, after);
    assert_eq!(read_item(&store, first).updated_at, updated_at);
}

#[test]
fn move_item_refuses_to_cross_the_estimate_group_boundary() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let known_first = queued_estimated_item(&store, sec, 1.0, 10, base);
    let known_second = queued_estimated_item(&store, sec, 2.0, 20, base);
    let unknown = queued_item(&store, sec, 3.0, base);
    // Known estimates display first regardless of priority.
    assert_eq!(
        lane_order(&store, sec),
        [known_first, known_second, unknown]
    );
    let known_priority = read_item(&store, known_second).priority;
    let unknown_priority = read_item(&store, unknown).priority;

    // A priority change cannot reorder across the group boundary, so the store
    // reports it instead of writing a value that changes nothing on screen.
    assert_eq!(
        store
            .move_item(known_second, MoveDirection::Down)
            .expect("boundary down"),
        MoveOutcome::EstimateGroupBoundary
    );
    assert_eq!(
        store
            .move_item(unknown, MoveDirection::Up)
            .expect("boundary up"),
        MoveOutcome::EstimateGroupBoundary
    );
    assert_eq!(
        lane_order(&store, sec),
        [known_first, known_second, unknown]
    );
    assert_eq!(read_item(&store, known_second).priority, known_priority);
    assert_eq!(read_item(&store, unknown).priority, unknown_priority);

    // Moves inside a group still work.
    assert_eq!(
        store
            .move_item(known_first, MoveDirection::Down)
            .expect("known down"),
        MoveOutcome::Moved
    );
    assert_eq!(
        lane_order(&store, sec),
        [known_second, known_first, unknown]
    );
    assert_eq!(
        store
            .move_item(known_first, MoveDirection::Up)
            .expect("known up"),
        MoveOutcome::Moved
    );
    assert_eq!(
        lane_order(&store, sec),
        [known_first, known_second, unknown]
    );
}

#[test]
fn move_item_renumbers_an_exhausted_gap_and_retries() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let head = queued_item(&store, sec, 1.0, base);
    // The next representable double leaves no midpoint between the two.
    let squeezed = queued_item(&store, sec, f64::from_bits(1.0_f64.to_bits() + 1), base);
    let tail = queued_item(&store, sec, 2.0, base);
    assert_eq!(lane_order(&store, sec), [head, squeezed, tail]);

    store.move_item(tail, MoveDirection::Up).expect("up");
    assert_eq!(lane_order(&store, sec), [head, tail, squeezed]);
    // The lane was renumbered to whole numbers, then the move retried between
    // the fresh neighbours.
    assert_eq!(read_item(&store, head).priority, 1.0);
    assert_eq!(read_item(&store, squeezed).priority, 2.0);
    assert_eq!(read_item(&store, tail).priority, 1.5);
}

#[test]
fn move_item_rejects_non_queued_items() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let inbox = make_item(ItemId::new(), base);
    store.insert_item(&inbox).expect("inbox");

    let mut reading = make_item(ItemId::new(), base);
    reading.section_id = Some(sec);
    reading.state = ItemState::Reading;
    reading.last_opened_at = Some(base);
    store.insert_item(&reading).expect("reading");

    let mut done = make_item(ItemId::new(), base);
    done.section_id = Some(sec);
    done.state = ItemState::Done;
    store.insert_item(&done).expect("done");

    for (id, state) in [
        (inbox.id, ItemState::Inbox),
        (reading.id, ItemState::Reading),
        (done.id, ItemState::Done),
    ] {
        let err = store
            .move_item(id, MoveDirection::Down)
            .expect_err("non-queued");
        assert!(matches!(err, StoreError::ReorderNotAllowed(rejected) if rejected == state));
    }

    let err = store
        .move_item(ItemId::new(), MoveDirection::Up)
        .expect_err("unknown");
    assert!(matches!(err, StoreError::NotFound));
    assert_eq!(read_item(&store, reading.id).state, ItemState::Reading);
}

#[test]
fn move_item_changes_only_the_target_lane() {
    let (_dir, store) = migrated_store();
    let first_lane = SectionId::new();
    let second_lane = SectionId::new();
    insert_section(&store, first_lane, "First", 0);
    insert_section(&store, second_lane, "Second", 1);
    let base = ts(1_700_000_000);

    let head = queued_item(&store, first_lane, 1.0, base);
    let middle = queued_item(&store, first_lane, 2.0, base);
    let tail = queued_item(&store, first_lane, 3.0, base);
    let other_head = queued_item(&store, second_lane, 1.0, base);
    let other_tail = queued_item(&store, second_lane, 2.0, base);

    let mut pinned = make_item(ItemId::new(), base);
    pinned.section_id = Some(first_lane);
    pinned.state = ItemState::Reading;
    pinned.priority = 9.0;
    pinned.last_opened_at = Some(base);
    store.insert_item(&pinned).expect("reading");

    store.move_item(head, MoveDirection::Down).expect("down");

    assert_eq!(
        lane_order(&store, first_lane),
        [pinned.id, middle, head, tail]
    );
    // Reading items are pinned by `last_opened_at`, not priority.
    assert_eq!(read_item(&store, pinned.id).priority, 9.0);
    // The other lane keeps its order and priorities.
    assert_eq!(lane_order(&store, second_lane), [other_head, other_tail]);
    assert_eq!(read_item(&store, other_head).priority, 1.0);
    assert_eq!(read_item(&store, other_tail).priority, 2.0);
}

#[test]
fn triage_many_appends_items_at_the_end_of_their_estimate_group_in_input_order() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    // A known estimate keeps the existing item in the leading group; the batch
    // is appended behind it, in input order, because the batch has an estimate.
    let mut existing_item = make_item(ItemId::new(), base);
    existing_item.section_id = Some(sec);
    existing_item.state = ItemState::Queued;
    existing_item.priority = 1.0;
    existing_item.est_minutes = Some(30);
    store.insert_item(&existing_item).expect("insert");
    let existing = existing_item.id;

    let mut third = make_item(ItemId::new(), base);
    third.est_minutes = Some(45);
    let first = make_item(ItemId::new(), base);
    let second = make_item(ItemId::new(), base);
    for item in [&third, &first, &second] {
        store.insert_item(item).expect("insert");
    }

    let (filed, section) = store
        .triage_many(
            &[third.id, first.id, second.id],
            "Lane",
            Some(10),
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect("triage many");

    assert_eq!(filed, 3);
    // The returned section is the lane the caller records as last used.
    assert_eq!(section.id, sec);
    assert_eq!(section.name, "Lane");
    assert_eq!(
        lane_order(&store, sec),
        [existing, third.id, first.id, second.id]
    );
    for id in [third.id, first.id, second.id] {
        let item = read_item(&store, id);
        assert_eq!(item.state, ItemState::Queued);
        assert_eq!(item.section_id, Some(sec));
        assert_eq!(item.est_minutes, Some(10));
        assert!(item.priority > read_item(&store, existing).priority);
    }
}

#[test]
fn triage_many_tails_each_item_inside_its_own_estimate_group() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    // Priorities deliberately invert the display groups: the known item has
    // the higher priority, so only group-aware append puts an unknown item at
    // the end of the unknown group with the small step from its own tail.
    let known = queued_estimated_item(&store, sec, 5_000.0, 30, base);
    let unknown = queued_item(&store, sec, 1.0, base);
    assert_eq!(lane_order(&store, sec), [known, unknown]);

    let mut known_new = make_item(ItemId::new(), base);
    known_new.est_minutes = Some(15);
    let unknown_new = make_item(ItemId::new(), base);
    for item in [&known_new, &unknown_new] {
        store.insert_item(item).expect("insert");
    }

    let (filed, section) = store
        .triage_many(
            &[known_new.id, unknown_new.id],
            "Lane",
            None,
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect("triage many");

    assert_eq!(filed, 2);
    assert_eq!(section.id, sec);
    assert_eq!(
        lane_order(&store, sec),
        [known, known_new.id, unknown, unknown_new.id]
    );
    // Each append steps from its own group's tail, not the whole lane's.
    assert_eq!(read_item(&store, known_new.id).priority, 6_024.0);
    assert_eq!(read_item(&store, unknown_new.id).priority, 1_025.0);
}

#[test]
fn triage_many_creates_the_named_lane_once() {
    let (_dir, store) = migrated_store();
    insert_section(&store, SectionId::new(), "Existing", 0);
    let base = ts(1_700_000_000);
    let mut first = make_item(ItemId::new(), base);
    first.est_minutes = Some(25);
    let second = make_item(ItemId::new(), base);
    store.insert_item(&first).expect("first");
    store.insert_item(&second).expect("second");

    let (filed, section) = store
        .triage_many(
            &[first.id, second.id],
            "  Fresh  ",
            None,
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect("triage many");

    assert_eq!(filed, 2);
    assert_eq!(section.name, "Fresh");
    assert_eq!(section.position, 1);
    assert_eq!(store.list_sections().expect("list").len(), 2);
    assert_eq!(lane_order(&store, section.id), [first.id, second.id]);
    // Without a batch estimate, an item's own estimate survives like
    // `triage_item` does.
    assert_eq!(read_item(&store, first.id).est_minutes, Some(25));
    assert_eq!(read_item(&store, second.id).est_minutes, None);
}

#[test]
fn triage_many_writes_nothing_when_an_item_is_not_inbox() {
    let (_dir, store) = migrated_store();
    let lane = SectionId::new();
    insert_section(&store, lane, "Lane", 0);
    let base = ts(1_700_000_000);

    let inbox = make_item(ItemId::new(), base);
    store.insert_item(&inbox).expect("inbox");
    let queued = queued_item(&store, lane, 4.0, base);

    let err = store
        .triage_many(
            &[inbox.id, queued],
            "Fresh",
            Some(5),
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect_err("non-inbox item");
    assert!(matches!(err, StoreError::Transition(_)));

    // Nothing from the batch survives: the inbox item stays put, the queued
    // item keeps its lane and priority, and the new section is never created.
    assert_eq!(read_item(&store, inbox.id).state, ItemState::Inbox);
    assert_eq!(read_item(&store, inbox.id).section_id, None);
    assert_eq!(read_item(&store, queued).section_id, Some(lane));
    assert_eq!(read_item(&store, queued).priority, 4.0);
    assert_eq!(store.list_sections().expect("list").len(), 1);
}

#[test]
fn triage_many_rejects_unknown_and_duplicate_items_without_writing() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let inbox = make_item(ItemId::new(), base);
    store.insert_item(&inbox).expect("inbox");

    let err = store
        .triage_many(
            &[inbox.id, ItemId::new()],
            "Fresh",
            None,
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect_err("unknown id");
    assert!(matches!(err, StoreError::NotFound));
    assert_eq!(read_item(&store, inbox.id).state, ItemState::Inbox);
    assert_eq!(store.list_sections().expect("list"), Vec::<Section>::new());

    // The same id twice would file the first copy before the second fails;
    // the transaction must roll that write back too.
    let err = store
        .triage_many(
            &[inbox.id, inbox.id],
            "Fresh",
            None,
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect_err("duplicate id");
    assert!(matches!(err, StoreError::Transition(_)));
    assert_eq!(read_item(&store, inbox.id).state, ItemState::Inbox);
    assert_eq!(store.list_sections().expect("list"), Vec::<Section>::new());
}

#[test]
fn triage_many_rejects_an_empty_batch_without_creating_a_lane() {
    let (_dir, store) = migrated_store();
    let err = store
        .triage_many(&[], "Fresh", None, &UuidGen, ts(1_700_000_000))
        .expect_err("empty batch");
    assert!(matches!(err, StoreError::EmptyBatch));
    assert_eq!(store.list_sections().expect("list"), Vec::<Section>::new());
}

#[test]
fn set_pages_writes_progress_and_position_and_preserves_other_columns() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Reading", 0);
    let added = ts(1_700_000_000);
    let saved_at = ts(1_700_000_600);

    let mut book = make_item(ItemId::new(), added);
    book.medium = Medium::Book;
    book.section_id = Some(sec);
    book.state = ItemState::Queued;
    book.title = "A Book".to_string();
    book.byline = Some("An Author".to_string());
    book.est_minutes = Some(600);
    book.priority = 3.5;
    book.notes = Some("keep this note".to_string());
    book.position_hint = Some("opening".to_string());
    store.insert_item(&book).expect("insert");

    store
        .set_pages(book.id, 150, 300, saved_at)
        .expect("set pages");

    let saved = read_item(&store, book.id);
    assert_eq!(saved.progress, 0.5);
    assert_eq!(saved.total_pages, Some(300));
    assert_eq!(saved.position_hint.as_deref(), Some("p. 150 / 300"));
    assert_eq!(saved.updated_at, saved_at);
    // Narrow write: every other column keeps what it had.
    assert_eq!(saved.title, "A Book");
    assert_eq!(saved.byline.as_deref(), Some("An Author"));
    assert_eq!(saved.medium, Medium::Book);
    assert_eq!(saved.section_id, Some(sec));
    assert_eq!(saved.state, ItemState::Queued);
    assert_eq!(saved.est_minutes, Some(600));
    assert_eq!(saved.priority, 3.5);
    assert_eq!(saved.notes.as_deref(), Some("keep this note"));
    assert_eq!(saved.added_at, added);
}

#[test]
fn set_pages_validates_bounds_and_rejects_archived_items() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Reading", 0);
    let base = ts(1_700_000_000);
    let book = queued_item(&store, sec, 1.0, base);

    for (page, total) in [(301, 300), (1, 0), (0, 0), (2, 1)] {
        let err = store
            .set_pages(book, page, total, base)
            .expect_err("invalid pages");
        assert!(matches!(err, StoreError::InvalidPages));
    }
    // A rejected call writes nothing.
    let after_errors = read_item(&store, book);
    assert_eq!(after_errors.total_pages, None);
    assert_eq!(after_errors.progress, 0.0);
    assert_eq!(after_errors.position_hint, None);

    // Zero is the not-started page and the full total completes the book.
    store.set_pages(book, 0, 100, base).expect("zero");
    assert_eq!(read_item(&store, book).progress, 0.0);
    store.set_pages(book, 100, 100, base).expect("full");
    assert_eq!(read_item(&store, book).progress, 1.0);

    // Done books may correct their page; archived books are hidden and refused.
    let mut done_book = make_item(ItemId::new(), base);
    done_book.medium = Medium::Book;
    done_book.section_id = Some(sec);
    done_book.state = ItemState::Done;
    store.insert_item(&done_book).expect("done book");
    store
        .set_pages(done_book.id, 10, 20, base)
        .expect("done book pages");
    assert_eq!(read_item(&store, done_book.id).progress, 0.5);

    let mut archived_book = make_item(ItemId::new(), base);
    archived_book.medium = Medium::Book;
    archived_book.section_id = Some(sec);
    archived_book.state = ItemState::Archived;
    store.insert_item(&archived_book).expect("archived book");
    let err = store
        .set_pages(archived_book.id, 1, 10, base)
        .expect_err("archived");
    assert!(matches!(
        err,
        StoreError::PagesNotAllowed(ItemState::Archived)
    ));

    let err = store
        .set_pages(ItemId::new(), 1, 10, base)
        .expect_err("unknown");
    assert!(matches!(err, StoreError::NotFound));
}

#[test]
fn set_pages_keeps_a_newer_updated_at() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Reading", 0);
    let added = ts(1_700_000_000);
    let later = ts(1_700_003_600);

    let mut book = make_item(ItemId::new(), added);
    book.medium = Medium::Book;
    book.section_id = Some(sec);
    book.state = ItemState::Queued;
    book.updated_at = later;
    store.insert_item(&book).expect("insert");

    store.set_pages(book.id, 20, 200, added).expect("set pages");
    assert_eq!(read_item(&store, book.id).updated_at, later);
    assert_eq!(read_item(&store, book.id).progress, 0.1);
}

#[test]
fn set_position_hint_writes_only_the_hint_and_clears_it() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Watch", 0);
    let added = ts(1_700_000_000);
    let saved_at = ts(1_700_000_600);

    let mut video = make_item(ItemId::new(), added);
    video.medium = Medium::Video;
    video.section_id = Some(sec);
    video.state = ItemState::Queued;
    video.title = "A Talk".to_string();
    video.est_minutes = Some(45);
    video.priority = 2.5;
    video.progress = 0.25;
    video.notes = Some("keep this note".to_string());
    store.insert_item(&video).expect("insert");

    let saved = store
        .set_position_hint(video.id, Some("12:30"), saved_at)
        .expect("set hint");
    assert_eq!(saved.position_hint.as_deref(), Some("12:30"));
    assert_eq!(saved.updated_at, saved_at);
    assert_eq!(saved.progress, 0.25);
    assert_eq!(saved.title, "A Talk");
    assert_eq!(saved.est_minutes, Some(45));
    assert_eq!(saved.priority, 2.5);
    assert_eq!(saved.notes.as_deref(), Some("keep this note"));

    // Whitespace normalizes to clearing the column.
    let cleared = store
        .set_position_hint(video.id, Some("   "), ts(1_700_000_900))
        .expect("clear hint");
    assert_eq!(cleared.position_hint, None);

    let cleared = store
        .set_position_hint(video.id, None, ts(1_700_001_000))
        .expect("clear hint explicitly");
    assert_eq!(cleared.position_hint, None);
}

#[test]
fn set_position_hint_bounds_size_and_rejects_control_text() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let video = make_item(ItemId::new(), base);
    store.insert_item(&video).expect("insert");

    let too_long = "x".repeat(300);
    let err = store
        .set_position_hint(video.id, Some(&too_long), base)
        .expect_err("oversized hint");
    assert!(matches!(err, StoreError::InvalidPositionHint));

    for bad in ["line\nbreak", "tab\tstop", "nul\0byte"] {
        let err = store
            .set_position_hint(video.id, Some(bad), base)
            .expect_err("control character");
        assert!(matches!(err, StoreError::InvalidPositionHint));
    }
    assert_eq!(read_item(&store, video.id).position_hint, None);

    let err = store
        .set_position_hint(ItemId::new(), Some("p. 1"), base)
        .expect_err("missing item");
    assert!(matches!(err, StoreError::NotFound));
}

#[test]
fn set_position_hint_allows_live_states_and_rejects_done_and_archived() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Watch", 0);
    let base = ts(1_700_000_000);

    for state in [ItemState::Inbox, ItemState::Queued, ItemState::Reading] {
        let mut video = make_item(ItemId::new(), base);
        video.medium = Medium::Video;
        if state != ItemState::Inbox {
            video.section_id = Some(sec);
        }
        video.state = state;
        store.insert_item(&video).expect("insert");
        store
            .set_position_hint(video.id, Some("p. 2"), base)
            .expect("live state");
        assert_eq!(
            read_item(&store, video.id).position_hint.as_deref(),
            Some("p. 2")
        );
    }

    for state in [ItemState::Done, ItemState::Archived] {
        let mut video = make_item(ItemId::new(), base);
        video.medium = Medium::Video;
        video.section_id = Some(sec);
        video.state = state;
        store.insert_item(&video).expect("insert");
        let err = store
            .set_position_hint(video.id, Some("p. 3"), base)
            .expect_err("closed state");
        assert!(matches!(err, StoreError::PositionHintNotAllowed(actual) if actual == state));
        assert_eq!(read_item(&store, video.id).position_hint, None);
    }
}

#[test]
fn set_position_hint_keeps_a_newer_updated_at() {
    let (_dir, store) = migrated_store();
    let added = ts(1_700_000_000);
    let later = ts(1_700_003_600);

    let mut paper = make_item(ItemId::new(), added);
    paper.medium = Medium::Paper;
    paper.updated_at = later;
    store.insert_item(&paper).expect("insert");

    store
        .set_position_hint(paper.id, Some("§3"), added)
        .expect("set hint");
    assert_eq!(read_item(&store, paper.id).updated_at, later);
    assert_eq!(
        read_item(&store, paper.id).position_hint.as_deref(),
        Some("§3")
    );
}

#[test]
fn set_notes_normalizes_blank_text_and_preserves_other_columns() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Build", 0);
    let added = ts(1_700_000_000);
    let mut project = make_item(ItemId::new(), added);
    project.medium = Medium::Project;
    project.section_id = Some(sec);
    project.state = ItemState::Queued;
    project.title = "Ship It".to_string();
    project.priority = 3.5;
    project.progress = 0.25;
    store.insert_item(&project).expect("insert");

    let saved = store
        .set_notes(project.id, Some("plan\nsecond line"), ts(1_700_000_600))
        .expect("set notes");
    assert_eq!(saved.notes.as_deref(), Some("plan\nsecond line"));
    assert_eq!(saved.updated_at, ts(1_700_000_600));
    assert_eq!(saved.title, "Ship It");
    assert_eq!(saved.priority, 3.5);
    assert_eq!(saved.progress, 0.25);

    for blank in [Some(""), Some("  \n\t "), None] {
        store
            .set_notes(project.id, Some("again"), ts(1_700_000_700))
            .expect("refill");
        let cleared = store
            .set_notes(project.id, blank, ts(1_700_000_800))
            .expect("clear");
        assert_eq!(cleared.notes, None, "{blank:?} must store NULL");
        assert_eq!(read_item(&store, project.id).notes, None);
    }

    let err = store
        .set_notes(ItemId::new(), Some("x"), added)
        .expect_err("missing item");
    assert!(matches!(err, StoreError::NotFound));
}

#[test]
fn set_notes_refuses_done_and_archived_inside_the_write() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Build", 0);
    let base = ts(1_700_000_000);
    for state in [ItemState::Done, ItemState::Archived] {
        let mut project = make_item(ItemId::new(), base);
        project.medium = Medium::Project;
        project.section_id = Some(sec);
        project.state = state;
        project.notes = Some("keep".to_string());
        store.insert_item(&project).expect("insert");
        let err = store
            .set_notes(project.id, Some("late"), base)
            .expect_err("closed state");
        assert!(matches!(err, StoreError::NotesNotAllowed(actual) if actual == state));
        assert_eq!(read_item(&store, project.id).notes.as_deref(), Some("keep"));
    }
}

#[test]
fn mark_consumed_opens_a_queued_item_and_completes_progress_in_one_write() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Watch", 0);
    let base = ts(1_700_000_000);
    let at = ts(1_700_000_600);

    let mut queued = make_item(ItemId::new(), base);
    queued.medium = Medium::Video;
    queued.section_id = Some(sec);
    queued.state = ItemState::Queued;
    store.insert_item(&queued).expect("insert");
    let item = store.mark_consumed(queued.id, at).expect("queued");
    assert_eq!(item.state, ItemState::Reading);
    assert_eq!(item.progress, 1.0);
    assert_eq!(item.last_opened_at, Some(at));
    assert_eq!(item.started_at, Some(at));

    // Already reading: only progress changes.
    let again = store
        .mark_consumed(queued.id, ts(1_700_000_900))
        .expect("reading");
    assert_eq!(again.state, ItemState::Reading);
    assert_eq!(again.progress, 1.0);
    assert_eq!(again.started_at, Some(at));
}

#[test]
fn mark_consumed_rejects_other_states_without_writing_anything() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Watch", 0);
    let base = ts(1_700_000_000);
    for state in [ItemState::Inbox, ItemState::Done, ItemState::Archived] {
        let mut video = make_item(ItemId::new(), base);
        video.medium = Medium::Video;
        if state != ItemState::Inbox {
            video.section_id = Some(sec);
        }
        video.state = state;
        store.insert_item(&video).expect("insert");
        let err = store
            .mark_consumed(video.id, ts(1_700_000_600))
            .expect_err("closed state");
        assert!(matches!(err, StoreError::ProgressNotAllowed(actual) if actual == state));
        let after = read_item(&store, video.id);
        assert_eq!(after.state, state);
        assert_eq!(after.progress, 0.0);
        assert_eq!(after.last_opened_at, None);
    }
    let err = store
        .mark_consumed(ItemId::new(), base)
        .expect_err("missing item");
    assert!(matches!(err, StoreError::NotFound));
}

#[test]
fn bring_back_returns_a_done_item_to_the_inbox_and_keeps_its_notes() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let later = ts(1_700_003_600);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    item.notes = Some("keep these notes".to_string());
    store.insert_item(&item).expect("insert");
    store.complete_item(item.id, base).expect("complete");

    assert!(store
        .bring_back_to_inbox(item.id, later)
        .expect("bring back"));

    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Inbox);
    assert_eq!(stored.section_id, None);
    assert_eq!(stored.finished_at, None);
    assert_eq!(stored.updated_at, later);
    assert_eq!(stored.notes.as_deref(), Some("keep these notes"));
}

#[test]
fn bring_back_leaves_an_active_item_alone() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);

    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");

    assert!(!store
        .bring_back_to_inbox(item.id, ts(1_700_003_600))
        .expect("bring back"));
    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Queued);
    assert_eq!(stored.section_id, Some(sec));
}

#[test]
fn undo_complete_restores_a_queued_item_exactly() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    item.priority = 3.5;
    store.insert_item(&item).expect("insert");

    let prior = store
        .complete_item_prior(item.id, ts(1_700_000_100))
        .expect("complete");
    assert_eq!(prior, ItemState::Queued);
    store
        .undo_complete(item.id, false, ts(1_700_000_100), ts(1_700_000_200))
        .expect("undo");

    let after = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(after.state, ItemState::Queued);
    assert_eq!(after.finished_at, None);
    assert_eq!(after.section_id, Some(sec));
    assert_eq!(after.priority, 3.5);
    assert_eq!(after.updated_at, ts(1_700_000_200));
}

#[test]
fn undo_complete_restores_a_reading_item_and_its_history() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");
    store.open_item(item.id, ts(1_700_000_050)).expect("open");
    let before = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(before.state, ItemState::Reading);

    let prior = store
        .complete_item_prior(item.id, ts(1_700_000_100))
        .expect("complete");
    assert_eq!(prior, ItemState::Reading);
    store
        .undo_complete(item.id, true, ts(1_700_000_100), ts(1_700_000_200))
        .expect("undo");

    let after = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(after.state, ItemState::Reading);
    assert_eq!(after.finished_at, None);
    assert_eq!(after.last_opened_at, before.last_opened_at);
    assert_eq!(after.started_at, before.started_at);
}

#[test]
fn undo_complete_refuses_an_item_that_is_no_longer_done() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");

    // Still queued: nothing was completed, so there is nothing to undo.
    assert!(matches!(
        store.undo_complete(item.id, false, base, base),
        Err(StoreError::UndoUnavailable)
    ));
    assert!(matches!(
        store.undo_complete(ItemId::new(), false, base, base),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn undo_complete_refuses_a_completion_that_was_redone_since() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");

    store
        .complete_item(item.id, ts(1_700_000_100))
        .expect("complete");
    // Another handle reopens and completes again, with a different finished_at.
    store
        .undo_complete(item.id, false, ts(1_700_000_100), ts(1_700_000_150))
        .expect("first undo");
    store
        .complete_item(item.id, ts(1_700_000_300))
        .expect("again");
    assert!(matches!(
        store.undo_complete(item.id, false, ts(1_700_000_100), ts(1_700_000_400)),
        Err(StoreError::UndoUnavailable)
    ));
    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.state, ItemState::Done);
}

#[test]
fn undo_complete_leaves_snooze_and_reading_history_alone() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");
    store
        .snooze_item(item.id, ts(1_700_900_000), base)
        .expect("snooze");
    store
        .complete_item(item.id, ts(1_700_000_100))
        .expect("complete");
    store
        .undo_complete(item.id, false, ts(1_700_000_100), ts(1_700_000_200))
        .expect("undo");
    let after = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(after.state, ItemState::Queued);
    assert_eq!(after.snoozed_until, Some(ts(1_700_900_000)));
    assert_eq!(after.last_opened_at, None);
    assert_eq!(after.started_at, None);
}

#[test]
fn snooze_item_prior_returns_the_value_it_replaced() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");
    assert_eq!(
        store
            .snooze_item_prior(item.id, ts(1_700_500_000), base)
            .expect("snooze"),
        None
    );
    assert_eq!(
        store
            .snooze_item_prior(item.id, ts(1_700_600_000), base)
            .expect("snooze"),
        Some(ts(1_700_500_000))
    );
}

#[test]
fn undo_snooze_restores_the_previous_value_only_while_it_is_unchanged() {
    let (_dir, store) = migrated_store();
    let sec = SectionId::new();
    insert_section(&store, sec, "Lane", 0);
    let base = ts(1_700_000_000);
    let until = ts(1_700_086_400);
    let mut item = make_item(ItemId::new(), base);
    item.section_id = Some(sec);
    item.state = ItemState::Queued;
    store.insert_item(&item).expect("insert");

    store.snooze_item(item.id, until, base).expect("snooze");
    store
        .undo_snooze(item.id, None, until, ts(1_700_000_100))
        .expect("undo");
    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.snoozed_until, None);

    // A different snooze was set in the meantime: undo must not clobber it.
    store.snooze_item(item.id, until, base).expect("snooze");
    let other = ts(1_700_172_800);
    store.snooze_item(item.id, other, base).expect("resnooze");
    assert!(matches!(
        store.undo_snooze(item.id, None, until, base),
        Err(StoreError::UndoUnavailable)
    ));
    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.snoozed_until, Some(other));
}

#[test]
fn undo_triage_returns_items_to_the_inbox_and_keeps_the_new_lane() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let mut first = make_item(ItemId::new(), base);
    first.est_minutes = Some(12);
    first.priority = 7.0;
    let second = make_item(ItemId::new(), base);
    for item in [&first, &second] {
        store.insert_item(item).expect("insert");
    }

    let (filed, section) = store
        .triage_many_filed(
            &[first.id, second.id],
            "Fresh lane",
            Some(20),
            &UuidGen,
            ts(1_700_000_600),
        )
        .expect("file");
    assert_eq!(filed.len(), 2);
    assert_eq!(read_item(&store, first.id).state, ItemState::Queued);

    let undone = store.undo_triage(&filed, ts(1_700_000_700)).expect("undo");
    assert_eq!(undone, 2);
    for original in [&first, &second] {
        let item = read_item(&store, original.id);
        assert_eq!(item.state, ItemState::Inbox);
        assert_eq!(item.section_id, None);
        assert_eq!(item.est_minutes, original.est_minutes);
        assert!((item.priority - original.priority).abs() < f64::EPSILON);
    }
    assert!(
        store
            .list_sections()
            .expect("sections")
            .iter()
            .any(|s| s.id == section.id),
        "the lane filing created stays"
    );
}

#[test]
fn undo_triage_skips_items_that_moved_on_and_fails_when_none_match() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let kept = make_item(ItemId::new(), base);
    let moved = make_item(ItemId::new(), base);
    for item in [&kept, &moved] {
        store.insert_item(item).expect("insert");
    }
    let (filed, _) = store
        .triage_many_filed(&[kept.id, moved.id], "Lane", None, &UuidGen, base)
        .expect("file");
    // Another handle finishes one of them after filing.
    store
        .complete_item(moved.id, ts(1_700_000_100))
        .expect("done");

    assert_eq!(
        store.undo_triage(&filed, ts(1_700_000_200)).expect("undo"),
        1
    );
    assert_eq!(read_item(&store, kept.id).state, ItemState::Inbox);
    assert_eq!(read_item(&store, moved.id).state, ItemState::Done);

    // Nothing left that still matches what filing left behind.
    assert!(matches!(
        store.undo_triage(&filed, ts(1_700_000_300)),
        Err(StoreError::UndoUnavailable)
    ));
}

#[test]
fn undo_triage_leaves_an_item_that_was_moved_to_another_lane() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let item = make_item(ItemId::new(), base);
    store.insert_item(&item).expect("insert");
    let (filed, _) = store
        .triage_many_filed(&[item.id], "Lane", None, &UuidGen, base)
        .expect("file");
    let other = SectionId::new();
    insert_section(&store, other, "Elsewhere", 5);
    let mut moved = read_item(&store, item.id);
    moved.section_id = Some(other);
    store.update_item(&moved).expect("move");
    assert!(matches!(
        store.undo_triage(&filed, ts(1_700_000_300)),
        Err(StoreError::UndoUnavailable)
    ));
    assert_eq!(read_item(&store, item.id).section_id, Some(other));
}

#[test]
fn undo_triage_keeps_an_estimate_and_priority_changed_after_filing() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let item = make_item(ItemId::new(), base);
    store.insert_item(&item).expect("insert");
    let (filed, _) = store
        .triage_many_filed(&[item.id], "Lane", None, &UuidGen, base)
        .expect("file");
    // Extraction or the API sets an estimate and a new priority after filing.
    let mut changed = read_item(&store, item.id);
    changed.est_minutes = Some(9);
    changed.priority = 42.5;
    store.update_item(&changed).expect("update");

    assert_eq!(
        store.undo_triage(&filed, ts(1_700_000_300)).expect("undo"),
        1
    );
    let stored = read_item(&store, item.id);
    assert_eq!(stored.state, ItemState::Inbox);
    assert_eq!(stored.section_id, None);
    assert_eq!(stored.est_minutes, Some(9));
    assert!((stored.priority - 42.5).abs() < f64::EPSILON);
}

#[test]
fn undo_triage_leaves_snoozed_and_reopened_items_alone() {
    let (_dir, store) = migrated_store();
    let base = ts(1_700_000_000);
    let snoozed = make_item(ItemId::new(), base);
    let opened = make_item(ItemId::new(), base);
    for item in [&snoozed, &opened] {
        store.insert_item(item).expect("insert");
    }
    let (filed, _) = store
        .triage_many_filed(&[snoozed.id, opened.id], "Lane", None, &UuidGen, base)
        .expect("file");
    let until = ts(1_700_086_400);
    store
        .snooze_item(snoozed.id, until, ts(1_700_000_050))
        .expect("snooze");
    // Opened, then put back as queued in the same lane.
    store.open_item(opened.id, ts(1_700_000_060)).expect("open");
    let mut back = read_item(&store, opened.id);
    back.state = ItemState::Queued;
    store.update_item(&back).expect("requeue");

    assert!(matches!(
        store.undo_triage(&filed, ts(1_700_000_300)),
        Err(StoreError::UndoUnavailable)
    ));
    assert_eq!(read_item(&store, snoozed.id).snoozed_until, Some(until));
    assert_eq!(read_item(&store, opened.id).state, ItemState::Queued);
}

mod delete_and_restore {
    use super::*;
    use lestuds_store::{CaptureGuard, Content};

    fn captured_article(store: &Store, section: SectionId, url: &str, secs: i64) -> Item {
        let mut item = make_item(ItemId::new(), ts(secs));
        item.url = Some(url.to_string());
        item.medium = Medium::Article;
        item.state = ItemState::Queued;
        item.section_id = Some(section);
        item.est_minutes = Some(7);
        store.insert_capture(&item, false).expect("capture");
        store.get_item(item.id).expect("get").expect("item")
    }

    #[test]
    fn restore_brings_back_every_column_content_search_and_jobs() {
        let (dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let item = captured_article(&store, section, "https://example.com/a", 1_700_000_000);
        store
            .put_content(
                item.id,
                &Content {
                    html: "<p>zebra stripes</p>".to_string(),
                    text: "zebra stripes".to_string(),
                    word_count: 2,
                },
            )
            .expect("content");
        store
            .set_notes(item.id, Some("my note"), ts(1_700_000_100))
            .expect("notes");
        store.open_item(item.id, ts(1_700_000_150)).expect("open");
        store
            .set_progress(item.id, 0.4, ts(1_700_000_200))
            .expect("progress");
        let before = store.get_item(item.id).unwrap().unwrap();

        let snapshot = store.delete_item_snapshot(item.id).expect("delete");
        assert!(store.get_item(item.id).unwrap().is_none());
        assert_eq!(store.search("zebra", 10).unwrap().len(), 0);
        assert!(store.get_content(item.id).unwrap().is_none());

        store.restore_item(&snapshot).expect("restore");
        assert_eq!(store.get_item(item.id).unwrap().unwrap(), before);
        assert_eq!(
            store.get_content(item.id).unwrap().unwrap().text,
            "zebra stripes"
        );
        assert_eq!(store.search("zebra", 10).unwrap().len(), 1);
        // The extraction job came back, so the item is still extracted.
        let jobs: i64 = Connection::open(dir.path().join("t.db"))
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM jobs WHERE item_id = ?1",
                [item.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(jobs, 1);
    }

    #[test]
    fn restore_keeps_the_lane_position() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let first = captured_article(&store, section, "https://example.com/1", 1_700_000_000);
        let second = captured_article(&store, section, "https://example.com/2", 1_700_000_001);
        let third = captured_article(&store, section, "https://example.com/3", 1_700_000_002);
        let order = |store: &Store| -> Vec<ItemId> {
            store
                .lane_items(section)
                .unwrap()
                .iter()
                .map(|i| i.id)
                .collect()
        };
        let before = order(&store);
        let snapshot = store.delete_item_snapshot(second.id).unwrap();
        assert_eq!(order(&store), vec![first.id, third.id]);
        store.restore_item(&snapshot).unwrap();
        assert_eq!(order(&store), before);
    }

    #[test]
    fn restore_refuses_when_the_url_was_captured_again() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let item = captured_article(&store, section, "https://example.com/a", 1_700_000_000);
        let snapshot = store.delete_item_snapshot(item.id).unwrap();
        let again = captured_article(&store, section, "https://example.com/a", 1_700_000_050);

        assert!(matches!(
            store.restore_item(&snapshot),
            Err(StoreError::UndoUnavailable)
        ));
        // The new capture is untouched and the old id stays gone.
        assert!(store.get_item(again.id).unwrap().is_some());
        assert!(store.get_item(item.id).unwrap().is_none());
    }

    #[test]
    fn restore_refuses_twice_and_for_a_missing_lane() {
        let (dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let item = captured_article(&store, section, "https://example.com/a", 1_700_000_000);
        let snapshot = store.delete_item_snapshot(item.id).unwrap();
        store.restore_item(&snapshot).unwrap();
        assert!(matches!(
            store.restore_item(&snapshot),
            Err(StoreError::UndoUnavailable)
        ));

        let snapshot = store.delete_item_snapshot(item.id).unwrap();
        Connection::open(dir.path().join("t.db"))
            .unwrap()
            .execute(
                "UPDATE sections SET archived_at = '2026-01-01T00:00:00Z'",
                [],
            )
            .unwrap();
        assert!(matches!(
            store.restore_item(&snapshot),
            Err(StoreError::UndoUnavailable)
        ));
    }

    #[test]
    fn deleting_a_missing_item_is_not_found() {
        let (_dir, store) = migrated_store();
        assert!(matches!(
            store.delete_item_snapshot(ItemId::new()),
            Err(StoreError::NotFound)
        ));
    }

    fn guard(item: &Item) -> CaptureGuard {
        CaptureGuard {
            created_after: item.added_at - time::Duration::seconds(1),
            section_id: item.section_id,
            priority: item.priority,
            title: item.title.clone(),
            est_minutes: item.est_minutes,
        }
    }

    fn extract(store: &Store, item: &Item, title: &str, minutes: u32) {
        let job = store.claim_job(ts(1_700_000_005)).unwrap().expect("job");
        store
            .finish_extraction(
                job.id,
                item.id,
                &lestuds_store::ExtractionWrite {
                    source_url: item.url.clone().unwrap(),
                    content: Content {
                        html: "<p>x</p>".to_string(),
                        text: "x".to_string(),
                        word_count: 1,
                    },
                    title: title.to_string(),
                    byline: None,
                    site: None,
                    est_minutes: minutes,
                },
                ts(1_700_000_006),
            )
            .unwrap();
    }

    fn set_title_and_estimate(store: &Store, id: ItemId, patch: &MetadataPatch) {
        store.update_metadata(id, patch, ts(1_700_000_010)).unwrap();
    }

    #[test]
    fn undo_refuses_an_edited_title_or_estimate() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let titled = captured_article(&store, section, "https://example.com/t", 1_700_000_000);
        let g = guard(&titled);
        set_title_and_estimate(
            &store,
            titled.id,
            &MetadataPatch {
                title: Some("Renamed".to_string()),
                ..MetadataPatch::default()
            },
        );
        assert!(matches!(
            store.delete_untouched_capture(titled.id, &g),
            Err(StoreError::UndoUnavailable)
        ));
        let estimated = captured_article(&store, section, "https://example.com/e2", 1_700_000_000);
        let g = guard(&estimated);
        set_title_and_estimate(
            &store,
            estimated.id,
            &MetadataPatch {
                est_minutes: Some(Some(30)),
                ..MetadataPatch::default()
            },
        );
        assert!(matches!(
            store.delete_untouched_capture(estimated.id, &g),
            Err(StoreError::UndoUnavailable)
        ));
        assert!(store.get_item(estimated.id).unwrap().is_some());
    }

    #[test]
    fn undo_survives_background_extraction() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        // A capture with no title of its own and no estimate: extraction fills both.
        let mut item = make_item(ItemId::new(), ts(1_700_000_000));
        item.url = Some("https://example.com/x".to_string());
        item.title = "https://example.com/x".to_string();
        item.medium = Medium::Article;
        item.state = ItemState::Queued;
        item.section_id = Some(section);
        item.est_minutes = None;
        store.insert_capture(&item, false).unwrap();
        let captured = store.get_item(item.id).unwrap().unwrap();
        let g = guard(&captured);
        extract(&store, &captured, "Page title", 9);
        let after = store.get_item(item.id).unwrap().unwrap();
        assert_eq!(after.title, "Page title");
        assert_eq!(after.est_minutes, Some(9));
        store.delete_untouched_capture(item.id, &g).unwrap();
        assert!(store.get_item(item.id).unwrap().is_none());
    }

    #[test]
    fn undo_refuses_a_user_estimate_after_extraction_filled_one() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let mut item = make_item(ItemId::new(), ts(1_700_000_000));
        item.url = Some("https://example.com/y".to_string());
        item.medium = Medium::Article;
        item.state = ItemState::Queued;
        item.section_id = Some(section);
        item.est_minutes = None;
        store.insert_capture(&item, false).unwrap();
        let captured = store.get_item(item.id).unwrap().unwrap();
        let g = guard(&captured);
        extract(&store, &captured, "", 9);
        set_title_and_estimate(
            &store,
            item.id,
            &MetadataPatch {
                est_minutes: Some(Some(45)),
                ..MetadataPatch::default()
            },
        );
        assert!(matches!(
            store.delete_untouched_capture(item.id, &g),
            Err(StoreError::UndoUnavailable)
        ));
    }

    #[test]
    fn undo_leaves_the_lane_in_place() {
        let (_dir, store) = migrated_store();
        let lane = SectionId::new();
        insert_section(&store, lane, "Made", 0);
        let item = captured_article(&store, lane, "https://example.com/s1", 1_700_000_000);
        store
            .delete_untouched_capture(item.id, &guard(&item))
            .unwrap();
        assert!(store.get_item(item.id).unwrap().is_none());
        assert!(store.get_section(lane).unwrap().is_some());
    }

    fn placeholder_capture(store: &Store, url: &str) -> Item {
        let section = SectionId::new();
        insert_section(store, section, "Lane", 0);
        let mut item = make_item(ItemId::new(), ts(1_700_000_000));
        item.url = Some(url.to_string());
        item.title = url.to_string();
        item.medium = Medium::Article;
        item.state = ItemState::Queued;
        item.section_id = Some(section);
        item.est_minutes = None;
        store.insert_capture(&item, false).unwrap();
        store.get_item(item.id).unwrap().unwrap()
    }

    #[test]
    fn undo_refuses_a_rename_made_before_extraction_finished() {
        let (_dir, store) = migrated_store();
        let captured = placeholder_capture(&store, "https://example.com/rn");
        let g = guard(&captured);
        set_title_and_estimate(
            &store,
            captured.id,
            &MetadataPatch {
                title: Some("My rename".to_string()),
                ..MetadataPatch::default()
            },
        );
        // Extraction leaves the renamed title alone.
        extract(&store, &captured, "Page title", 9);
        assert_eq!(
            store.get_item(captured.id).unwrap().unwrap().title,
            "My rename"
        );
        assert!(matches!(
            store.delete_untouched_capture(captured.id, &g),
            Err(StoreError::UndoUnavailable)
        ));
    }

    #[test]
    fn undo_refuses_a_rename_after_extraction_wrote_a_title() {
        let (_dir, store) = migrated_store();
        let captured = placeholder_capture(&store, "https://example.com/rn2");
        let g = guard(&captured);
        extract(&store, &captured, "Page title", 9);
        set_title_and_estimate(
            &store,
            captured.id,
            &MetadataPatch {
                title: Some("Later rename".to_string()),
                ..MetadataPatch::default()
            },
        );
        assert!(matches!(
            store.delete_untouched_capture(captured.id, &g),
            Err(StoreError::UndoUnavailable)
        ));
    }

    #[test]
    fn undo_refuses_a_rename_when_extraction_produced_no_title() {
        let (_dir, store) = migrated_store();
        let captured = placeholder_capture(&store, "https://example.com/rn3");
        let g = guard(&captured);
        extract(&store, &captured, "", 9);
        set_title_and_estimate(
            &store,
            captured.id,
            &MetadataPatch {
                title: Some("Mine".to_string()),
                ..MetadataPatch::default()
            },
        );
        assert!(matches!(
            store.delete_untouched_capture(captured.id, &g),
            Err(StoreError::UndoUnavailable)
        ));
    }

    #[test]
    fn a_restore_through_another_store_blocks_the_capture_undo() {
        let (dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let item = captured_article(&store, section, "https://example.com/two", 1_700_000_000);
        let other = Store::open(&dir.path().join("t.db")).unwrap();
        let snapshot = other.delete_item_snapshot(item.id).unwrap();
        other.restore_item(&snapshot).unwrap();
        assert!(matches!(
            store.delete_untouched_capture(item.id, &guard(&item)),
            Err(StoreError::UndoUnavailable)
        ));
        assert!(store.get_item(item.id).unwrap().is_some());
    }

    #[test]
    fn restore_prunes_stale_markers() {
        let (dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let a = captured_article(&store, section, "https://example.com/pa", 1_700_000_000);
        let b = captured_article(&store, section, "https://example.com/pb", 1_700_000_001);
        let snap = store.delete_item_snapshot(a.id).unwrap();
        store.restore_item(&snap).unwrap();
        let db = Connection::open(dir.path().join("t.db")).unwrap();
        db.execute(
            "UPDATE restored_items SET restored_at = '2000-01-01T00:00:00.000Z'",
            [],
        )
        .unwrap();
        let snap = store.delete_item_snapshot(b.id).unwrap();
        store.restore_item(&snap).unwrap();
        let count: i64 = db
            .query_row("SELECT count(*) FROM restored_items", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn restored_items_are_not_undoable_as_captures() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let item = captured_article(&store, section, "https://example.com/r", 1_700_000_000);
        let snapshot = store.delete_item_snapshot(item.id).unwrap();
        store.restore_item(&snapshot).unwrap();
        assert!(matches!(
            store.delete_untouched_capture(item.id, &guard(&item)),
            Err(StoreError::UndoUnavailable)
        ));
        assert!(store.get_item(item.id).unwrap().is_some());
    }

    #[test]
    fn restore_re_pends_dismissed_verdicts_and_relinks_suggestions() {
        let (dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);
        let item = captured_article(&store, section, "https://example.com/v", 1_700_000_000);
        let db = Connection::open(dir.path().join("t.db")).unwrap();
        db.execute(
            "INSERT INTO runs (id, kind, section_id, status, started_at, finished_at) \
             VALUES ('run1', 'audit', ?1, 'finished', '2026-01-01T00:00:00Z', '2026-01-01T00:00:01Z')",
            [section.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, medium, \
               rationale, status, existing_item_id, created_at) \
             VALUES ('sug1', 'run1', ?1, 'https://example.com/v', 'k', 'T', 'article', 'r', \
               'duplicate', ?2, '2026-01-01T00:00:00Z')",
            [section.to_string(), item.id.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO verdicts (id, run_id, item_id, grade, reason, proposed_action, status, created_at) \
             VALUES ('ver1', 'run1', ?1, 'dated', 'old', 'delete', 'pending', '2026-01-01T00:00:00Z')",
            [item.id.to_string()],
        )
        .unwrap();

        let snapshot = store.delete_item_snapshot(item.id).unwrap();
        let status = |sql: &str| -> (String, Option<String>) {
            db.query_row(sql, [], |r| Ok((r.get(0)?, r.get(1).ok())))
                .unwrap()
        };
        assert_eq!(
            status("SELECT status, NULL FROM verdicts WHERE id = 'ver1'").0,
            "dismissed"
        );
        assert!(
            status("SELECT 'x', existing_item_id FROM suggestions WHERE id = 'sug1'")
                .1
                .is_none()
        );

        store.restore_item(&snapshot).unwrap();
        assert_eq!(
            status("SELECT status, NULL FROM verdicts WHERE id = 'ver1'").0,
            "pending"
        );
        assert_eq!(
            status("SELECT 'x', existing_item_id FROM suggestions WHERE id = 'sug1'").1,
            Some(item.id.to_string())
        );
    }

    #[test]
    fn untouched_capture_is_deleted_and_touched_ones_are_kept() {
        let (_dir, store) = migrated_store();
        let section = SectionId::new();
        insert_section(&store, section, "Lane", 0);

        let fresh = captured_article(&store, section, "https://example.com/a", 1_700_000_000);
        store
            .delete_untouched_capture(fresh.id, &guard(&fresh))
            .unwrap();
        assert!(store.get_item(fresh.id).unwrap().is_none());

        let opened = captured_article(&store, section, "https://example.com/b", 1_700_000_000);
        store.open_item(opened.id, ts(1_700_000_010)).unwrap();
        let noted = captured_article(&store, section, "https://example.com/c", 1_700_000_000);
        store
            .set_notes(noted.id, Some("n"), ts(1_700_000_010))
            .unwrap();
        let reprioritised =
            captured_article(&store, section, "https://example.com/d", 1_700_000_000);
        store
            .update_metadata(
                reprioritised.id,
                &MetadataPatch {
                    priority: Some(3.0),
                    ..MetadataPatch::default()
                },
                ts(1_700_000_010),
            )
            .unwrap();
        let old = captured_article(&store, section, "https://example.com/e", 1_700_000_000);
        for (item, guard) in [
            (&opened, guard(&opened)),
            (&noted, guard(&noted)),
            (
                &reprioritised,
                CaptureGuard {
                    priority: 1.0,
                    ..guard(&reprioritised)
                },
            ),
            (
                &old,
                CaptureGuard {
                    created_after: ts(1_700_000_500),
                    ..guard(&old)
                },
            ),
            (
                &old,
                CaptureGuard {
                    section_id: None,
                    ..guard(&old)
                },
            ),
        ] {
            assert!(
                matches!(
                    store.delete_untouched_capture(item.id, &guard),
                    Err(StoreError::UndoUnavailable)
                ),
                "{}",
                item.title
            );
            assert!(store.get_item(item.id).unwrap().is_some());
        }
        assert!(matches!(
            store.delete_untouched_capture(ItemId::new(), &guard(&old)),
            Err(StoreError::NotFound)
        ));
    }
}
