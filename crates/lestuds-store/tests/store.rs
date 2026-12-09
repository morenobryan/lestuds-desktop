//! Integration tests for the store foundation: pragmas, migrations, FTS5 and
//! the reader pool.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::mpsc;
use std::thread;

use lestuds_store::{Store, StoreError};
use rusqlite::Connection;

#[test]
fn fresh_database_migrates_to_the_latest_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    assert_eq!(store.schema_version().expect("version"), 0);
    store.migrate().expect("migrate");
    assert_eq!(store.schema_version().expect("version"), 9);
}

#[test]
fn migration_is_idempotent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("first migrate");
    store.migrate().expect("second migrate");
    assert_eq!(store.schema_version().expect("version"), 9);
}

#[test]
fn wal_and_busy_timeout_are_enabled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&dir.path().join("t.db")).expect("open");

    let mode: String = store
        .with_reader(|conn| conn.query_row("PRAGMA journal_mode", [], |row| row.get(0)))
        .expect("journal_mode");
    assert_eq!(mode, "wal");

    let busy: i64 = store
        .with_reader(|conn| conn.query_row("PRAGMA busy_timeout", [], |row| row.get(0)))
        .expect("busy_timeout");
    assert_eq!(busy, 5000);

    let fk: i64 = store
        .with_reader(|conn| conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0)))
        .expect("foreign_keys");
    assert_eq!(fk, 1);
}

#[test]
fn fts5_is_available() {
    let conn = Connection::open_in_memory().expect("open");
    conn.execute_batch("CREATE VIRTUAL TABLE probe USING fts5 (x);")
        .expect("fts5 probe");
}

#[test]
fn concurrent_reads_work_while_writer_is_active() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.db");
    let mut store = Store::open(&path).expect("open");
    store.migrate().expect("migrate");

    let writer = Connection::open(&path).expect("writer connection");
    let (ready_tx, ready_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();

    let writer_thread = thread::spawn(move || {
        writer.execute_batch("BEGIN IMMEDIATE;").expect("begin");
        writer
            .execute(
                "INSERT INTO sections (id, name, name_key, kind, position, is_focus) \
                 VALUES ('sec-1', 'Section', 'section', 'evergreen', 0, 0)",
                [],
            )
            .expect("insert");
        ready_tx.send(()).expect("signal ready");
        // Hold the write transaction open until the reader has finished.
        done_rx.recv().expect("reader finished");
        writer.execute_batch("COMMIT;").expect("commit");
    });

    ready_rx
        .recv()
        .expect("writer acquired its write transaction");

    // The reader pool must still answer while the writer holds its transaction.
    // In WAL mode the reader sees the last committed snapshot (zero rows) rather
    // than blocking behind the writer's uncommitted insert.
    let count: i64 = store
        .with_reader(|conn| conn.query_row("SELECT count(*) FROM sections", [], |row| row.get(0)))
        .expect("read while writer active");
    assert_eq!(count, 0);

    done_tx.send(()).expect("release writer");
    writer_thread.join().expect("writer finished");
}

#[test]
fn ensuring_section_waits_for_concurrent_writer_before_lookup() {
    use lestuds_core::UuidGen;
    use time::OffsetDateTime;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let mut store = Store::open(&path).unwrap();
    store.migrate().unwrap();
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch(
            "BEGIN IMMEDIATE;
         INSERT INTO sections (id, name, name_key, kind, position, is_focus)
         VALUES ('12345678-0000-0000-0000-000000000001', 'Shared', 'shared', 'evergreen', 3, 0);",
        )
        .unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let thread = thread::spawn(move || {
        started_tx.send(()).unwrap();
        result_tx
            .send(store.ensure_section("shared", &mut UuidGen, OffsetDateTime::UNIX_EPOCH))
            .unwrap();
    });
    started_rx.recv().unwrap();
    let early = result_rx.recv_timeout(std::time::Duration::from_millis(200));
    writer.execute_batch("COMMIT;").unwrap();
    let section = early
        .unwrap_or_else(|_| result_rx.recv().unwrap())
        .expect("concurrent ensure");
    thread.join().unwrap();
    assert_eq!(section.name, "Shared");
    assert_eq!(section.position, 3);
}

#[test]
fn open_in_memory_migrates_to_the_latest_version() {
    let mut store = Store::open_in_memory().expect("open");
    assert_eq!(store.schema_version().expect("version"), 0);
    store.migrate().expect("migrate");
    assert_eq!(store.schema_version().expect("version"), 9);
}

#[test]
fn section_kind_check_rejects_unknown_values() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.db");
    let mut store = Store::open(&path).expect("open");
    store.migrate().expect("migrate");

    // Direct SQL against the migrated schema (Task 8 owns the insert API).
    let conn = Connection::open(&path).expect("connection");

    conn.execute(
        "INSERT INTO sections (id, name, name_key, kind, position, is_focus) \
         VALUES ('sec-e', 'Evergreen', 'evergreen', 'evergreen', 0, 0)",
        [],
    )
    .expect("evergreen accepted");

    conn.execute(
        "INSERT INTO sections (id, name, name_key, kind, position, is_focus) \
         VALUES ('sec-f', 'Fast moving', 'fast-moving', 'fast-moving', 1, 0)",
        [],
    )
    .expect("fast-moving accepted");

    let rejected = conn.execute(
        "INSERT INTO sections (id, name, name_key, kind, position, is_focus) \
         VALUES ('sec-q', 'Queue', 'queue', 'queue', 2, 0)",
        [],
    );
    assert!(rejected.is_err(), "pre-spec 'queue' kind must be rejected");
}

mod sections {
    use super::*;

    use lestuds_core::{Section, SectionId, SectionKind, UuidGen};
    use time::OffsetDateTime;

    // File-backed so each test gets its own database; the shared-cache
    // in-memory URI is one database per process and would leak state (and
    // contend on the schema lock) across parallel tests.
    fn migrated_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&dir.path().join("t.db")).expect("open");
        store.migrate().expect("migrate");
        (dir, store)
    }

    fn section(name: &str, position: i32, is_focus: bool) -> Section {
        Section {
            id: SectionId::new(),
            name: name.to_string(),
            kind: SectionKind::Evergreen,
            position,
            is_focus,
            colour: None,
        }
    }

    fn now() -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }

    #[test]
    fn sections_list_in_position_order() {
        let (_dir, store) = migrated_store();

        // Insert out of order so the list must re-sort by position.
        for s in [
            section("Third", 2, false),
            section("First", 0, false),
            section("Second", 1, false),
        ] {
            store.insert_section(&s).expect("insert");
        }

        let listed = store.list_sections().expect("list");
        let names: Vec<&str> = listed.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["First", "Second", "Third"]);
    }

    #[test]
    fn duplicate_section_names_are_rejected_case_insensitively() {
        let (_dir, store) = migrated_store();
        store
            .insert_section(&section("AI", 0, false))
            .expect("first");

        let err = store
            .insert_section(&section("ai", 1, false))
            .expect_err("duplicate name");
        assert!(matches!(err, StoreError::DuplicateSection));
    }

    #[test]
    fn only_one_focus_section_can_exist() {
        let (_dir, store) = migrated_store();
        store
            .insert_section(&section("Focus", 0, true))
            .expect("first focus");

        // `list_sections` reports `is_focus` back.
        let listed = store.list_sections().expect("list");
        assert_eq!(listed.len(), 1);
        assert!(listed[0].is_focus);

        let err = store
            .insert_section(&section("Other", 1, true))
            .expect_err("second focus");
        assert!(matches!(err, StoreError::DuplicateFocus));
    }

    #[test]
    fn empty_section_name_is_rejected() {
        let (_dir, store) = migrated_store();
        let err = store
            .insert_section(&section("   ", 0, false))
            .expect_err("empty name");
        assert!(matches!(err, StoreError::InvalidSectionName));
    }

    #[test]
    fn ensure_section_returns_existing_case_insensitively() {
        let (_dir, store) = migrated_store();
        let mut ids = UuidGen;

        let first = store
            .ensure_section("AI", &mut ids, now())
            .expect("first ensure");
        let second = store
            .ensure_section("ai", &mut ids, now())
            .expect("second ensure");

        assert_eq!(first.id, second.id);
        assert_eq!(first.name, second.name);
        assert_eq!(store.list_sections().expect("list").len(), 1);
    }

    #[test]
    fn ensure_section_appends_at_the_end() {
        let (_dir, store) = migrated_store();
        store
            .insert_section(&section("Zero", 0, false))
            .expect("zero");
        store
            .insert_section(&section("One", 1, false))
            .expect("one");

        let mut ids = UuidGen;
        let added = store
            .ensure_section("Two", &mut ids, now())
            .expect("ensure");

        assert_eq!(added.position, 2);
        assert_eq!(added.kind, SectionKind::Evergreen);
        assert!(!added.is_focus);
    }

    #[test]
    fn insert_section_with_kind_appends_and_is_lookupable() {
        let (_dir, store) = migrated_store();
        store
            .insert_section(&section("Zero", 0, false))
            .expect("zero");

        let created = store
            .insert_section_with_kind("  News  ", SectionKind::FastMoving, &UuidGen)
            .expect("create");

        assert_eq!(created.name, "News");
        assert_eq!(created.kind, SectionKind::FastMoving);
        assert_eq!(created.position, 1);
        assert!(!created.is_focus);
        assert_eq!(store.get_section(created.id).expect("get"), Some(created));
    }

    #[test]
    fn insert_section_with_kind_rejects_duplicate_names() {
        let (_dir, store) = migrated_store();
        store
            .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
            .expect("first");

        let duplicate = store
            .insert_section_with_kind(" ai ", SectionKind::FastMoving, &UuidGen)
            .expect_err("duplicate");
        assert!(matches!(duplicate, StoreError::DuplicateSection));
        assert_eq!(store.list_sections().expect("list").len(), 1);
    }

    #[test]
    fn get_section_hides_archived_sections() {
        let (_dir, store) = migrated_store();
        let archived = store
            .insert_section_with_kind("Old", SectionKind::Evergreen, &UuidGen)
            .expect("create");
        store
            .with_reader(|conn| {
                conn.execute(
                    "UPDATE sections SET archived_at = '2024-01-01T00:00:00.000000000Z' \
                     WHERE id = ?1",
                    [archived.id.to_string()],
                )
            })
            .expect("archive");

        assert_eq!(store.get_section(archived.id).expect("get"), None);
    }

    /// The ids of every section the store reports as the focus.
    fn focus_ids(store: &Store) -> Vec<SectionId> {
        store
            .list_sections()
            .expect("list")
            .into_iter()
            .filter(|section| section.is_focus)
            .map(|section| section.id)
            .collect()
    }

    #[test]
    fn set_focus_moves_the_single_focus_to_the_target() {
        let (_dir, store) = migrated_store();
        let first = store
            .insert_section_with_kind("First", SectionKind::Evergreen, &UuidGen)
            .expect("first");
        let second = store
            .insert_section_with_kind("Second", SectionKind::Evergreen, &UuidGen)
            .expect("second");

        store.set_focus(Some(first.id)).expect("focus first");
        assert_eq!(focus_ids(&store), [first.id]);

        // Focusing another section clears the previous focus in the same
        // transaction, so there is never a moment with two.
        store.set_focus(Some(second.id)).expect("focus second");
        assert_eq!(focus_ids(&store), [second.id]);

        let listed = store.list_sections().expect("list");
        assert_eq!(
            listed
                .iter()
                .find(|section| section.is_focus)
                .map(|s| s.name.as_str()),
            Some("Second")
        );
    }

    #[test]
    fn set_focus_none_clears_the_focus() {
        let (_dir, store) = migrated_store();
        let only = store
            .insert_section_with_kind("Only", SectionKind::Evergreen, &UuidGen)
            .expect("only");
        store.set_focus(Some(only.id)).expect("focus");
        assert_eq!(focus_ids(&store), [only.id]);

        store.set_focus(None).expect("clear");
        assert_eq!(focus_ids(&store), Vec::<SectionId>::new());

        // Clearing an already empty focus is a no-op, not an error.
        store.set_focus(None).expect("clear again");
        assert_eq!(focus_ids(&store), Vec::<SectionId>::new());
    }

    #[test]
    fn set_focus_rejects_archived_and_unknown_sections() {
        let (_dir, store) = migrated_store();
        let live = store
            .insert_section_with_kind("Live", SectionKind::Evergreen, &UuidGen)
            .expect("live");
        let archived = store
            .insert_section_with_kind("Archived", SectionKind::Evergreen, &UuidGen)
            .expect("archived");
        store
            .with_reader(|conn| {
                conn.execute(
                    "UPDATE sections SET archived_at = '2024-01-01T00:00:00.000000000Z' \
                     WHERE id = ?1",
                    [archived.id.to_string()],
                )
            })
            .expect("archive");
        store.set_focus(Some(live.id)).expect("focus live");

        let err = store
            .set_focus(Some(archived.id))
            .expect_err("archived focus");
        assert!(matches!(err, StoreError::InvalidSection));
        assert_eq!(focus_ids(&store), [live.id]);

        let err = store
            .set_focus(Some(SectionId::new()))
            .expect_err("unknown focus");
        assert!(matches!(err, StoreError::InvalidSection));
        // A rejected call rolls back the clear, so the live focus survives.
        assert_eq!(focus_ids(&store), [live.id]);
    }
}

mod content {
    use super::*;

    use lestuds_core::{Item, ItemId, Medium, NewItem};
    use time::OffsetDateTime;

    // File-backed so each test gets its own database (see the `sections` note).
    fn migrated_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&dir.path().join("t.db")).expect("open");
        store.migrate().expect("migrate");
        (dir, store)
    }

    fn now() -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }

    fn insert_item(store: &Store, title: &str) -> Item {
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: None,
                title: title.to_string(),
                medium: Medium::Project,
                section_id: None,
                est_minutes: None,
            },
            now(),
        )
        .expect("item");
        store.insert_item(&item).expect("insert");
        item
    }

    fn content(html: &str, text: &str, word_count: u32) -> lestuds_store::Content {
        lestuds_store::Content {
            html: html.to_string(),
            text: text.to_string(),
            word_count,
        }
    }

    #[test]
    fn search_finds_a_phrase_in_the_body() {
        let (_dir, store) = migrated_store();
        let item = insert_item(&store, "Bench notes");
        store
            .put_content(
                item.id,
                &content("<p>hi</p>", "the bench ranks by the shape of the moment", 9),
            )
            .expect("put content");

        let hits = store.search("shape of the moment", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_id, item.id);
        assert!(hits[0].snippet.contains("shape"));
        assert!(hits[0].snippet.contains(lestuds_store::HIT_START));
        assert!(!hits[0].snippet.contains('['));
        assert!(lestuds_store::bracket_snippet(&hits[0].snippet).contains("[shape]"));
    }

    #[test]
    fn marker_characters_in_the_body_are_not_indexed() {
        let (_dir, store) = migrated_store();
        let item = insert_item(&store, "Icons");
        store
            .put_content(
                item.id,
                &content(
                    "<p>hi</p>",
                    "an \u{E000}icon\u{E001} glyph before the shape",
                    6,
                ),
            )
            .expect("put content");

        let hits = store.search("shape", 10).expect("search");
        assert_eq!(hits.len(), 1);
        // Only the real match is marked: one start and one end marker.
        let snippet = &hits[0].snippet;
        assert_eq!(snippet.matches(lestuds_store::HIT_START).count(), 1);
        assert_eq!(snippet.matches(lestuds_store::HIT_END).count(), 1);
        assert!(lestuds_store::bracket_snippet(snippet).contains("[shape]"));
    }

    #[test]
    fn search_finds_title_matches_without_content() {
        let (_dir, store) = migrated_store();
        let item = insert_item(&store, "Attention Is All You Need");

        let hits = store.search("attention", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].item_id, item.id);
    }

    #[test]
    fn renaming_an_item_updates_the_fts_title() {
        let (_dir, store) = migrated_store();
        let mut item = insert_item(&store, "Old Title Words");
        assert_eq!(store.search("old", 10).expect("old present").len(), 1);

        item.title = "Renamed Distinct Words".to_string();
        item.updated_at = now();
        store.update_item(&item).expect("update");

        assert_eq!(store.search("old", 10).expect("old gone").len(), 0);
        assert_eq!(store.search("renamed", 10).expect("new present").len(), 1);
    }

    #[test]
    fn updating_content_replaces_search_body() {
        let (_dir, store) = migrated_store();
        let item = insert_item(&store, "Replacement");
        store
            .put_content(item.id, &content("<p>a</p>", "the quick brown fox", 4))
            .expect("first");

        assert_eq!(store.search("quick", 10).expect("quick present").len(), 1);

        store
            .put_content(item.id, &content("<p>b</p>", "the lazy dog", 3))
            .expect("second");

        assert_eq!(store.search("quick", 10).expect("quick gone").len(), 0);
        assert_eq!(store.search("lazy", 10).expect("lazy present").len(), 1);
    }

    #[test]
    fn deleting_an_item_removes_its_fts_rows() {
        let (_dir, store) = migrated_store();
        let item = insert_item(&store, "Disappearing Act");
        store
            .put_content(
                item.id,
                &content("<p>x</p>", "a uniquely deletable phrase", 4),
            )
            .expect("put");

        assert_eq!(
            store.search("deletable", 10).expect("body present").len(),
            1
        );

        store.delete_item(item.id).expect("delete");

        assert_eq!(store.search("deletable", 10).expect("body gone").len(), 0);
        assert_eq!(
            store.search("disappearing", 10).expect("title gone").len(),
            0
        );
    }

    #[test]
    fn search_escapes_fts_syntax() {
        let (_dir, store) = migrated_store();
        insert_item(&store, "Operators");

        // FTS5 operators must be treated as literal text, never as syntax.
        let hits = store
            .search("AND OR ( \" * NEAR:", 10)
            .expect("no sql error");
        assert_eq!(hits.len(), 0);
    }

    #[test]
    fn search_honors_limit() {
        let (_dir, store) = migrated_store();
        for title in ["alpha one", "beta one", "gamma one"] {
            insert_item(&store, title);
        }

        let hits = store.search("one", 2).expect("search");
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn search_empty_query_returns_nothing() {
        let (_dir, store) = migrated_store();
        insert_item(&store, "Something");

        assert_eq!(store.search("", 10).expect("empty").len(), 0);
        assert_eq!(store.search("   ", 10).expect("whitespace").len(), 0);
    }

    #[test]
    fn put_content_round_trips_through_get_content() {
        let (_dir, store) = migrated_store();
        let item = insert_item(&store, "Roundtrip");
        let stored = content("<article><p>x</p></article>", "hello world", 2);

        store.put_content(item.id, &stored).expect("put");

        assert_eq!(
            store.get_content(item.id).expect("get").expect("some"),
            stored
        );
        assert_eq!(
            store
                .get_item(item.id)
                .expect("item")
                .expect("item")
                .word_count,
            Some(2)
        );
    }
}

#[test]
fn open_existing_refuses_a_missing_database_without_creating_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("missing.db");

    let error = Store::open_existing(&path)
        .err()
        .expect("a missing database is an error");
    assert!(matches!(error, StoreError::Sqlite(_)));
    assert!(
        !path.exists(),
        "open_existing must never create the database file"
    );
    assert_eq!(
        std::fs::read_dir(dir.path())
            .expect("read data directory")
            .count(),
        0,
        "no database or sidecar may be created"
    );
}

#[test]
fn open_existing_opens_an_existing_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.db");

    {
        let mut store = Store::open(&path).expect("create");
        store.migrate().expect("migrate");
    }

    let mut store = Store::open_existing(&path).expect("open an existing database");
    assert_eq!(store.schema_version().expect("schema version"), 9);
    store.migrate().expect("migrate is idempotent");
}

#[test]
fn open_existing_cannot_recreate_a_file_that_vanished_before_the_open() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.db");

    {
        let mut store = Store::open(&path).expect("create");
        store.migrate().expect("migrate");
    }
    // This is the point where an `is_file` check would have passed.
    assert!(path.is_file(), "the database exists before the race");
    std::fs::remove_file(&path).expect("simulate removal before the open");

    let error = Store::open_existing(&path)
        .err()
        .expect("the vanished file is refused");
    assert!(matches!(error, StoreError::Sqlite(_)));
    assert!(
        !path.exists(),
        "the no-create open cannot turn a vanished file into a new database"
    );
}

#[test]
fn a_version_two_database_upgrades_to_the_latest_keeping_its_data() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.db");
    {
        let mut store = Store::open(&path).expect("open");
        store.migrate().expect("migrate");
    }
    {
        // Rewind to the schema as shipped at version 2.
        let conn = Connection::open(&path).expect("raw");
        conn.execute_batch(
            "DROP TRIGGER sync_sections_insert; DROP TRIGGER sync_sections_update; \
             DROP TRIGGER sync_sections_delete; DROP TRIGGER sync_items_insert; \
             DROP TRIGGER sync_items_update_progress; DROP TRIGGER sync_items_update_item; \
             DROP TRIGGER sync_items_delete; DROP TRIGGER sync_content_insert; \
             DROP TRIGGER sync_content_update; DROP TRIGGER sync_content_delete; \
             DROP TABLE sync_outbox; DROP TABLE sync_records; DROP TABLE sync_state; \
             DROP TABLE sync_deferred; DROP TABLE sync_aliases; DROP TABLE sync_applying; \
             DROP TABLE restored_items; \
             DROP TABLE item_fts_map; \
             DROP TABLE item_fts; \
             CREATE VIRTUAL TABLE item_fts USING fts5 (item_id UNINDEXED, title, body); \
             ALTER TABLE item_content DROP COLUMN extracted_title; \
             ALTER TABLE sections DROP COLUMN colour; \
             PRAGMA user_version = 2;",
        )
        .expect("rewind");
    }
    let mut store = Store::open(&path).expect("reopen");
    assert_eq!(store.schema_version().expect("version"), 2);
    store.migrate().expect("upgrade");
    assert_eq!(store.schema_version().expect("version"), 9);
    let conn = Connection::open(&path).expect("raw");
    conn.execute("SELECT item_id, restored_at FROM restored_items", [])
        .expect("table exists");
    conn.execute("SELECT colour FROM sections", [])
        .expect("lane colour column exists");
    conn.execute("SELECT extracted_title FROM item_content", [])
        .expect("column exists");
}
