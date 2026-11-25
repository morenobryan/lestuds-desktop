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
fn fresh_database_migrates_to_version_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    assert_eq!(store.schema_version().expect("version"), 0);
    store.migrate().expect("migrate");
    assert_eq!(store.schema_version().expect("version"), 1);
}

#[test]
fn migration_is_idempotent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("first migrate");
    store.migrate().expect("second migrate");
    assert_eq!(store.schema_version().expect("version"), 1);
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
fn open_in_memory_migrates_to_version_one() {
    let mut store = Store::open_in_memory().expect("open");
    assert_eq!(store.schema_version().expect("version"), 0);
    store.migrate().expect("migrate");
    assert_eq!(store.schema_version().expect("version"), 1);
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
}
