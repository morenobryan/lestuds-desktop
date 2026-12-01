//! Integration tests for verified backups, naming and retention.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::{Path, PathBuf};

use lestuds_core::{Item, ItemId, Medium, NewItem};
use lestuds_store::{Content, Store};
use rusqlite::{Connection, OpenFlags};
use time::{Date, Duration, OffsetDateTime};

fn migrated_store(path: &Path) -> Store {
    let mut store = Store::open(path).expect("open");
    store.migrate().expect("migrate");
    store
}

/// A fixed instant so dates and same-day suffixes are deterministic.
fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("timestamp")
}

fn insert_item(store: &Store, title: &str, now: OffsetDateTime) -> ItemId {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: title.to_string(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    item.id
}

fn content(text: &str) -> Content {
    Content {
        html: format!("<p>{text}</p>"),
        text: text.to_string(),
        word_count: u32::try_from(text.split_whitespace().count()).expect("word count"),
    }
}

fn wal_path(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_os_string();
    name.push("-wal");
    PathBuf::from(name)
}

fn open_read_only(path: &Path) -> Connection {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open backup")
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count")
}

fn backup_name(date: Date) -> String {
    format!(
        "lestuds-{:04}-{:02}-{:02}.db",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}

#[test]
fn populated_database_backs_up_to_a_valid_same_schema_copy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    let first = insert_item(&store, "First note", now);
    let second = insert_item(&store, "Second note", now);
    store
        .put_content(first, &content("alpha beta gamma"))
        .expect("content");
    store
        .put_content(second, &content("delta epsilon"))
        .expect("content");

    let backups = dir.path().join("backups");
    let info = store.backup_now(&backups, now).expect("backup");

    assert!(info.path.is_file());
    assert_eq!(info.created_at.date(), now.date());
    assert!(info.size_bytes > 0);
    assert!(file_name(&info.path).starts_with("lestuds-"));
    assert!(info
        .path
        .extension()
        .is_some_and(|extension| extension == "db"));

    let conn = open_read_only(&info.path);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("version");
    assert_eq!(version, store.schema_version().expect("schema version"));
    assert_eq!(version, 2);
    assert_eq!(count(&conn, "items"), 2);
    assert_eq!(count(&conn, "item_content"), 2);
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity");
    assert_eq!(integrity, "ok");
}

#[test]
fn wal_writes_made_before_the_backup_are_included() {
    let dir = tempfile::tempdir().expect("tempdir");
    let database = dir.path().join("t.db");
    let store = migrated_store(&database);
    let now = fixed_now();

    let item = insert_item(&store, "Only in the WAL", now);
    store
        .put_content(item, &content("a wal only phrase"))
        .expect("content");

    let wal = wal_path(&database);
    let wal_len = fs::metadata(&wal).expect("wal exists").len();
    assert!(wal_len > 0, "the write should still be in the WAL");

    let backups = dir.path().join("backups");
    let info = store.backup_now(&backups, now).expect("backup");

    let conn = open_read_only(&info.path);
    assert_eq!(count(&conn, "items"), 1);
    assert_eq!(count(&conn, "item_content"), 1);
    let text: String = conn
        .query_row("SELECT text FROM item_content", [], |row| row.get(0))
        .expect("text");
    assert_eq!(text, "a wal only phrase");
}

#[test]
fn a_second_backup_on_the_same_day_gets_a_time_suffix() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();
    let backups = dir.path().join("backups");

    let first = store.backup_now(&backups, now).expect("first");
    let second = store.backup_now(&backups, now).expect("second");

    assert_eq!(
        file_name(&first.path),
        format!("lestuds-{}.db", "2027-01-15")
    );
    assert!(
        file_name(&second.path).starts_with("lestuds-2027-01-15-"),
        "got {}",
        file_name(&second.path)
    );
    assert!(first.path.is_file());
    assert!(second.path.is_file());
    assert_eq!(store.list_backups(&backups).expect("list").len(), 2);
}

#[test]
fn prune_keeps_the_newest_fourteen_and_ignores_unrelated_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    let oldest = Date::from_calendar_date(2026, time::Month::January, 1).expect("date");
    let mut expected = Vec::new();
    for offset in 0..20 {
        let date = oldest + Duration::days(offset);
        let name = backup_name(date);
        fs::write(backups.join(&name), b"placeholder").expect("write");
        expected.push(name);
    }

    let unrelated = [
        "notes.txt",
        "lestuds-not-a-date.db",
        "lestuds-2026-01-01.txt",
    ];
    for name in unrelated {
        fs::write(backups.join(name), b"keep me").expect("unrelated");
    }
    let nested = backups.join("sub");
    fs::create_dir_all(&nested).expect("nested");
    fs::write(nested.join("lestuds-2020-01-01.db"), b"nested").expect("nested file");

    let removed = store.prune_backups(&backups, 14).expect("prune");
    assert_eq!(removed, 6);

    let listed = store.list_backups(&backups).expect("list");
    assert_eq!(listed.len(), 14);
    let names: Vec<String> = listed.iter().map(|info| file_name(&info.path)).collect();
    assert_eq!(names, expected[6..]);

    for name in unrelated {
        assert!(backups.join(name).is_file(), "{name} must survive");
    }
    assert!(nested.join("lestuds-2020-01-01.db").is_file());
}

#[test]
fn an_unwritable_directory_leaves_no_partial_backup() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    fs::set_permissions(&backups, fs::Permissions::from_mode(0o500)).expect("read only");

    let error = store
        .backup_now(&backups, fixed_now())
        .expect_err("must fail");
    let _ = error;

    fs::set_permissions(&backups, fs::Permissions::from_mode(0o700)).expect("restore");
    let entries: Vec<_> = fs::read_dir(&backups)
        .expect("read")
        .collect::<Result<_, _>>()
        .expect("entries");
    assert!(entries.is_empty(), "a failed backup left a partial file");
}

#[test]
fn backup_due_tracks_the_local_date_of_the_newest_backup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    let now = fixed_now();

    assert!(store.backup_due(&backups, now).expect("missing dir is due"));

    store.backup_now(&backups, now).expect("backup");
    assert!(!store.backup_due(&backups, now).expect("backed up today"));

    let tomorrow = now + Duration::days(1);
    assert!(store.backup_due(&backups, tomorrow).expect("new day"));

    store.backup_now(&backups, tomorrow).expect("next backup");
    assert!(!store.backup_due(&backups, tomorrow).expect("backed up"));
}
