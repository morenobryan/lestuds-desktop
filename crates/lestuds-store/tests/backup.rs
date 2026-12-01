//! Integration tests for verified backups, naming and retention.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::{Duration as StdDuration, SystemTime};

use lestuds_core::{Item, ItemId, Medium, NewItem};
use lestuds_store::{Content, Store, DEFAULT_BACKUP_RETENTION, MAX_BACKUP_COLLISION_SUFFIX};
use rusqlite::{Connection, OpenFlags};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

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

fn date_stem(date: Date) -> String {
    format!(
        "lestuds-{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

fn backup_name(date: Date) -> String {
    format!("{}.db", date_stem(date))
}

fn timed_backup_name(now: OffsetDateTime, sequence: u32) -> String {
    let time = now.time();
    let stem = format!(
        "{}-{:02}{:02}{:02}",
        date_stem(now.date()),
        time.hour(),
        time.minute(),
        time.second()
    );
    if sequence == 0 {
        format!("{stem}.db")
    } else {
        format!("{stem}-{sequence}.db")
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}

fn local_instant(year: i32, month: Month, day: u8, hour: u8, minute: u8) -> OffsetDateTime {
    let date = Date::from_calendar_date(year, month, day).expect("date");
    let time = Time::from_hms(hour, minute, 0).expect("time");
    let offset = UtcOffset::from_hms(-5, 0, 0).expect("offset");
    PrimitiveDateTime::new(date, time).assume_offset(offset)
}

/// Every entry name in `dir`, sorted so assertions are stable.
fn directory_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read backup directory")
        .map(|entry| file_name(&entry.expect("entry").path()))
        .collect();
    names.sort();
    names
}

fn set_modified(path: &Path, modified: SystemTime) {
    let file = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open temporary file");
    file.set_times(fs::FileTimes::new().set_modified(modified))
        .expect("set modification time");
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
    assert!(!first.has_time, "a date-only name has no real time");
    assert!(second.has_time, "the suffixed name carries a real time");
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

    assert_eq!(DEFAULT_BACKUP_RETENTION, 14);
    let removed = store
        .prune_backups(&backups, DEFAULT_BACKUP_RETENTION)
        .expect("prune");
    assert_eq!(removed, 6);

    let listed = store.list_backups(&backups).expect("list");
    assert_eq!(listed.len(), DEFAULT_BACKUP_RETENTION);
    let names: Vec<String> = listed.iter().map(|info| file_name(&info.path)).collect();
    assert_eq!(names, expected[6..]);

    for name in unrelated {
        assert!(backups.join(name).is_file(), "{name} must survive");
    }
    assert!(nested.join("lestuds-2020-01-01.db").is_file());
}

#[test]
fn a_backup_directory_that_is_a_file_leaves_no_partial_backup() {
    // A filesystem-level write failure that is not sensitive to running as root:
    // the directory path exists but is not a directory.
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::write(&backups, b"not a directory").expect("blocking file");

    let error = store
        .backup_now(&backups, fixed_now())
        .expect_err("must fail");
    assert!(matches!(error, lestuds_store::StoreError::Io(_)));

    assert!(backups.is_file(), "the blocking file must be unchanged");
    assert_eq!(
        fs::read(&backups).expect("read blocking file"),
        b"not a directory"
    );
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

#[test]
fn a_backup_is_due_once_per_local_day_across_the_utc_boundary() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");

    // 23:30 in UTC-05:00 is already the next UTC day, but still 1 December locally.
    let late = local_instant(2026, Month::December, 1, 23, 30);
    let utc = late.to_offset(UtcOffset::UTC);
    assert_eq!(
        utc.date(),
        Date::from_calendar_date(2026, Month::December, 2).expect("utc date")
    );

    assert!(store.backup_due(&backups, late).expect("first local day"));
    let first = store.backup_now(&backups, late).expect("backup");
    assert_eq!(file_name(&first.path), "lestuds-2026-12-01.db");
    assert!(!store.backup_due(&backups, late).expect("same local day"));

    // 00:10 on 2 December locally shares the *same* UTC date as `late`; only a
    // local-date check can notice that a new day began.
    let after_midnight = local_instant(2026, Month::December, 2, 0, 10);
    assert_eq!(
        after_midnight.to_offset(UtcOffset::UTC).date(),
        utc.date(),
        "both instants fall on the same UTC date"
    );
    assert!(store
        .backup_due(&backups, after_midnight)
        .expect("new local day"));
    let second = store
        .backup_now(&backups, after_midnight)
        .expect("second local-day backup");
    assert_eq!(file_name(&second.path), "lestuds-2026-12-02.db");
    assert!(!store
        .backup_due(&backups, after_midnight)
        .expect("backed up for the local day"));
}

#[test]
fn concurrent_backups_on_the_same_day_do_not_overwrite_one_another() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    let now = fixed_now();
    let barrier = Arc::new(Barrier::new(2));

    let created: Vec<PathBuf> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let backups = backups.clone();
                let store = &store;
                scope.spawn(move || {
                    barrier.wait();
                    store.backup_now(&backups, now).expect("backup").path
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("backup thread"))
            .collect()
    });

    let mut unique = created.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        2,
        "backups overwrote one another: {created:?}"
    );

    let listed = store.list_backups(&backups).expect("list");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed.iter().filter(|info| info.has_time).count(), 1);
    for info in &listed {
        let conn = open_read_only(&info.path);
        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .expect("integrity");
        assert_eq!(integrity, "ok");
    }

    let leftovers: Vec<String> = directory_names(&backups)
        .into_iter()
        .filter(|name| {
            Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files left behind: {leftovers:?}"
    );
}

#[test]
fn two_simultaneous_backups_at_an_occupied_second_get_distinct_suffixes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");
    let now = fixed_now();

    // The date-only and plain `-HHMMSS` names are already taken. Two manual
    // backups in the same second must fall through to distinct numeric suffixes
    // rather than both failing on the same timed name.
    fs::write(backups.join(backup_name(now.date())), b"existing date")
        .expect("existing date backup");
    fs::write(backups.join(timed_backup_name(now, 0)), b"existing timed")
        .expect("existing timed backup");

    let barrier = Arc::new(Barrier::new(2));
    let created = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let barrier = Arc::clone(&barrier);
                let backups = backups.clone();
                let store = &store;
                scope.spawn(move || {
                    barrier.wait();
                    store.backup_now(&backups, now).expect("backup")
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("backup thread"))
            .collect::<Vec<_>>()
    });

    let mut paths: Vec<PathBuf> = created.iter().map(|info| info.path.clone()).collect();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 2, "backups overwrote one another: {created:?}");
    assert!(created.iter().all(|info| info.has_time));
    let mut sequences: Vec<u32> = created.iter().map(|info| info.sequence).collect();
    sequences.sort_unstable();
    assert_eq!(sequences, vec![1, 2]);

    let listed = store.list_backups(&backups).expect("list");
    assert_eq!(listed.len(), 4, "two seeded names plus two new copies");
    assert!(directory_names(&backups).iter().all(|name| !Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))));
}

#[test]
fn list_backups_skips_a_dangling_symlink() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("tempdir");
        let store = migrated_store(&dir.path().join("t.db"));
        let backups = dir.path().join("backups");
        fs::create_dir_all(&backups).expect("backups dir");
        let valid = backup_name(Date::from_calendar_date(2026, Month::January, 1).expect("date"));
        fs::write(backups.join(&valid), b"backup").expect("valid backup");
        symlink(
            backups.join("missing.db"),
            backups.join("lestuds-2026-01-02.db"),
        )
        .expect("dangling symlink");
        // A link that points at a real backup must not be listed either: only
        // regular files are backups, and the link must never be followed.
        symlink(backups.join(&valid), backups.join("lestuds-2026-01-03.db"))
            .expect("link to a real backup");

        let listed = store
            .list_backups(&backups)
            .expect("symlinks are tolerated");
        assert_eq!(listed.len(), 1);
        assert_eq!(file_name(&listed[0].path), valid);
    }
}

#[test]
fn backup_now_reports_the_same_metadata_as_list_backups() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    let now = local_instant(2026, Month::December, 1, 9, 15);

    let returned = store.backup_now(&backups, now).expect("backup");
    let listed = store.list_backups(&backups).expect("list");
    let stored = listed
        .iter()
        .find(|info| info.path == returned.path)
        .expect("the published backup is listed");
    assert_eq!(
        &returned, stored,
        "both views must report the same metadata"
    );
    assert_eq!(returned.created_at, stored.created_at);
    assert_eq!(returned.size_bytes, stored.size_bytes);
    assert_eq!(returned.has_time, stored.has_time);
    assert_eq!(returned.sequence, stored.sequence);
}

#[test]
fn a_destination_collision_removes_the_temporary_copy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    let date = Date::from_calendar_date(2026, Month::December, 1).expect("date");
    let time = Time::from_hms(12, 34, 56).expect("time");
    let now = PrimitiveDateTime::new(date, time).assume_utc();

    // Occupy the date name and every bounded same-second retry so the failure
    // happens after the temporary copy exists.
    let mut expected = vec![backup_name(now.date()), timed_backup_name(now, 0)];
    for sequence in 1..=MAX_BACKUP_COLLISION_SUFFIX {
        expected.push(timed_backup_name(now, sequence));
    }
    for name in &expected {
        fs::write(backups.join(name), b"existing").expect("existing backup");
    }

    let error = store
        .backup_now(&backups, now)
        .expect_err("every same-day destination is occupied");
    assert!(matches!(
        error,
        lestuds_store::StoreError::InvalidBackupPath(_)
    ));
    assert!(error.to_string().contains("already exists"));

    let names = directory_names(&backups);
    expected.sort();
    assert_eq!(names, expected);
    assert!(
        names.iter().all(|name| !Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("tmp"))),
        "a failed backup left a temporary file: {names:?}"
    );
}

#[test]
fn a_backup_sweeps_stale_temporary_files_but_keeps_fresh_ones() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    let stale = backups.join(".lestuds-backup-999-0.tmp");
    let fresh = backups.join(".lestuds-backup-999-1.tmp");
    fs::write(&stale, b"stale").expect("stale temp");
    fs::write(&fresh, b"fresh").expect("fresh temp");
    let two_days = StdDuration::from_hours(48);
    set_modified(&stale, SystemTime::now() - two_days);

    store.backup_now(&backups, fixed_now()).expect("backup");

    assert!(
        !stale.try_exists().expect("stat stale"),
        "stale temp survived"
    );
    assert!(fresh.is_file(), "a fresh temp belongs to a live backup");
    assert_eq!(store.list_backups(&backups).expect("list").len(), 1);
}

#[test]
fn the_stale_temporary_sweep_uses_a_one_day_cutoff() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let backups = dir.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    let temp = backups.join(".lestuds-backup-999-0.tmp");
    fs::write(&temp, b"temp").expect("temp file");
    set_modified(&temp, SystemTime::now());

    let removed = store
        .sweep_stale_backup_temps(&backups, OffsetDateTime::now_utc())
        .expect("sweep");
    assert_eq!(removed, 0, "a fresh temp is not stale");
    assert!(temp.is_file());

    let future = OffsetDateTime::now_utc() + Duration::days(2);
    let removed = store
        .sweep_stale_backup_temps(&backups, future)
        .expect("sweep");
    assert_eq!(removed, 1);
    assert!(!temp.try_exists().expect("stat temp"));
}
