//! M5 lifecycle acceptance: drive the real `lestuds` binary for backup and export.
//!
//! These tests seed a temporary data directory through the store, then exercise
//! the shipped binary exactly as a user would: take verified backups, export the
//! same library as JSON and Markdown, exercise retention, and prove that failed
//! destinations leave nothing behind.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use assert_cmd::Command;
use lestuds_core::{Item, ItemId, Medium, NewItem, SectionId, SectionKind, UuidGen};
use lestuds_store::{config, paths, Content, Store, DEFAULT_BACKUP_RETENTION};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use time::{Duration, OffsetDateTime};

/// The item ids seeded into the store, used to find each item in an export.
struct Seeded {
    first: ItemId,
    second: ItemId,
    third: ItemId,
}

fn lestuds() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lestuds"))
}

fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("timestamp")
}

fn content(text: &str) -> Content {
    Content {
        html: format!("<p>{text}</p>"),
        text: text.to_string(),
        word_count: u32::try_from(text.split_whitespace().count()).expect("word count"),
    }
}

fn insert_item(
    store: &Store,
    title: &str,
    medium: Medium,
    url: Option<&str>,
    section_id: Option<SectionId>,
    now: OffsetDateTime,
) -> ItemId {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_string),
            title: title.to_string(),
            medium,
            section_id,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert item");
    item.id
}

/// Seed one section, three items and content for the first item.
///
/// The titles cover a normal item with stored text, an item that falls back to
/// its URL, and an item with a traversal-looking title that falls back to the
/// title while still producing a safe Markdown filename.
fn seed_home(home: &Path) -> Seeded {
    let mut store = Store::open(&paths::database_path(home)).expect("open store");
    store.migrate().expect("migrate store");
    let now = fixed_now();

    let section = store
        .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
        .expect("section");

    let first = insert_item(
        &store,
        "First item",
        Medium::Article,
        Some("https://example.com/first"),
        Some(section.id),
        now,
    );
    store
        .put_content(first, &content("alpha beta"))
        .expect("content");

    let second = insert_item(
        &store,
        "Second item",
        Medium::Article,
        Some("https://example.com/second"),
        None,
        now,
    );
    let third = insert_item(
        &store,
        "../Escape/Me: A Story?",
        Medium::Project,
        None,
        None,
        now,
    );

    Seeded {
        first,
        second,
        third,
    }
}

fn backup(home: &Path) -> Output {
    lestuds()
        .arg("backup")
        .env("LESTUDS_HOME", home)
        .output()
        .expect("run backup")
}

fn export_json(home: &Path, path: &Path, include_text: bool) -> Output {
    let mut command = lestuds();
    command.args(["export", "--json"]).arg(path);
    if include_text {
        command.arg("--include-text");
    }
    command
        .env("LESTUDS_HOME", home)
        .output()
        .expect("run export --json")
}

fn export_markdown(home: &Path, dir: &Path) -> Output {
    lestuds()
        .args(["export", "--markdown"])
        .arg(dir)
        .env("LESTUDS_HOME", home)
        .output()
        .expect("run export --markdown")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Run a successful backup and return the path printed on its single output line.
fn run_backup(home: &Path) -> PathBuf {
    let output = backup(home);
    assert_success(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(lines.len(), 1, "backup prints one path: {stdout}");
    PathBuf::from(lines[0].trim())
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

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read file")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .expect("file name")
        .to_string_lossy()
        .into_owned()
}

/// Every entry name in `dir`, sorted so assertions are stable.
fn directory_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read directory")
        .map(|entry| file_name(&entry.expect("entry").path()))
        .collect();
    names.sort();
    names
}

/// Temporary files this project's writers use (backup and atomic file writes).
fn temporary_names(dir: &Path) -> Vec<String> {
    directory_names(dir)
        .into_iter()
        .filter(|name| name.starts_with(".tmp") || name.starts_with(".lestuds-backup-"))
        .collect()
}

/// The body after the YAML front matter, with trailing newlines removed.
fn body_of(document: &str) -> &str {
    let rest = document.strip_prefix("---\n").expect("front matter start");
    let (front, body) = rest
        .split_once("\n---\n\n")
        .expect("front matter terminator");
    assert!(front.contains("added_at:"), "front matter: {front}");
    body.trim_end_matches('\n')
}

fn document_for(documents: &[String], id: ItemId) -> &str {
    let needle = format!("id: \"{id}\"");
    documents
        .iter()
        .find(|document| document.contains(&needle))
        .expect("document for item")
}

#[test]
fn backup_creates_a_verified_copy_and_a_second_same_day_backup_is_distinct() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_home(home.path());

    let first = run_backup(home.path());
    assert!(first.is_file(), "the printed backup path must exist");
    assert_eq!(
        first.parent(),
        Some(paths::backups_dir(home.path()).as_path()),
        "the backup lives under <home>/backups"
    );

    let conn = open_read_only(&first);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("schema version");
    let store = Store::open(&paths::database_path(home.path())).expect("open store");
    assert_eq!(
        version,
        store.schema_version().expect("store schema version"),
        "the backup must carry the live schema version"
    );
    assert_eq!(count(&conn, "items"), 3);
    assert_eq!(count(&conn, "item_content"), 1);
    let text: String = conn
        .query_row("SELECT text FROM item_content", [], |row| row.get(0))
        .expect("stored text");
    assert_eq!(text, "alpha beta");
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .expect("integrity check");
    assert_eq!(integrity, "ok");

    let second = run_backup(home.path());
    assert!(second.is_file());
    assert_ne!(first, second, "a second backup must be a distinct file");

    let first_name = file_name(&first);
    let second_name = file_name(&second);
    assert!(first_name.starts_with("lestuds-"), "{first_name}");
    assert!(
        Path::new(&first_name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("db")),
        "{first_name}"
    );
    assert!(second_name.starts_with("lestuds-"), "{second_name}");
    assert!(
        Path::new(&second_name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("db")),
        "{second_name}"
    );

    // "lestuds-" is 8 bytes and the date is 10 bytes.
    let first_date = &first_name[8..18];
    if second_name.starts_with(&format!("lestuds-{first_date}")) {
        let suffix = &second_name["lestuds-".len() + first_date.len()..second_name.len() - 3];
        assert!(
            suffix.starts_with('-'),
            "a second same-day backup needs a time suffix: {second_name}"
        );
        let digits: String = suffix.chars().filter(char::is_ascii_digit).collect();
        assert!(
            digits.len() >= 6,
            "the same-day suffix must carry HHMMSS: {second_name}"
        );
    } else {
        // The two runs straddled local midnight; each day's first backup is
        // date-only and still distinct, which is the invariant that matters.
        assert_ne!(first_date, &second_name[8..18]);
    }

    let listed = store
        .list_backups(&paths::backups_dir(home.path()))
        .expect("list backups");
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|info| info.path == first));
    assert!(listed.iter().any(|info| info.path == second));
}

#[test]
fn json_export_is_versioned_complete_and_never_carries_secrets() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_home(home.path());
    let (mut settings, token) = config::init(home.path()).expect("config and token");
    settings
        .paired_origins
        .push("https://unique-origin.example".to_string());
    settings.save(home.path()).expect("save config");
    let token = token.expose().to_string();

    let exports = home.path().join("exports");
    fs::create_dir(&exports).expect("exports directory");

    let metadata = exports.join("metadata.json");
    let output = export_json(home.path(), &metadata, false);
    assert_success(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("3 items"), "summary: {stdout}");
    assert!(stdout.contains("1 section"), "summary: {stdout}");
    assert!(stdout.contains("1 file"), "summary: {stdout}");

    let raw = read(&metadata);
    let document: Value = serde_json::from_str(&raw).expect("parse JSON export");
    assert_eq!(document["format"], "lestuds-export");
    assert_eq!(document["version"], 1);
    assert!(document["exported_at"]
        .as_str()
        .is_some_and(|timestamp| !timestamp.is_empty()));
    assert_eq!(
        document["sections"]
            .as_array()
            .expect("sections array")
            .len(),
        1
    );
    let items = document["items"].as_array().expect("items array");
    assert_eq!(items.len(), 3);
    for entry in items {
        assert!(
            entry.get("content").is_none(),
            "stored text must be opt-in: {entry}"
        );
    }

    let mut keys: Vec<&str> = document
        .as_object()
        .expect("JSON object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["exported_at", "format", "items", "sections", "version"]
    );
    assert!(
        !raw.contains(&token),
        "the bearer token must never be exported"
    );
    assert!(!raw.contains("unique-origin.example"));
    for forbidden in [
        "\"token\"",
        "\"config\"",
        "\"paired_origins\"",
        "\"section_commands\"",
    ] {
        assert!(
            !raw.contains(forbidden),
            "{forbidden} must not appear in an export"
        );
    }

    // An existing destination is refused and no partial file appears.
    let existing = exports.join("existing.json");
    fs::write(&existing, b"keep me").expect("existing export");
    let before = directory_names(&exports);
    let output = export_json(home.path(), &existing, false);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("already exists"), "stderr: {stderr}");
    assert_eq!(fs::read(&existing).expect("existing export"), b"keep me");
    assert_eq!(
        directory_names(&exports),
        before,
        "a refused export leaves no partial or temporary file"
    );
}

#[test]
fn json_export_include_text_adds_stored_content_only() {
    let home = tempfile::tempdir().expect("tempdir");
    let seeded = seed_home(home.path());
    let (_, token) = config::init(home.path()).expect("config and token");
    let token = token.expose().to_string();

    let exports = home.path().join("exports");
    fs::create_dir(&exports).expect("exports directory");
    let with_text = exports.join("with-text.json");
    let output = export_json(home.path(), &with_text, true);
    assert_success(&output);

    let raw = read(&with_text);
    assert!(
        !raw.contains(&token),
        "the bearer token must never be exported"
    );
    let document: Value = serde_json::from_str(&raw).expect("parse text export");
    let items = document["items"].as_array().expect("items array");
    let first = items
        .iter()
        .find(|entry| entry["item"]["id"] == seeded.first.to_string())
        .expect("first item");
    assert_eq!(first["content"]["text"], "alpha beta");
    assert_eq!(first["content"]["word_count"], 2);
    assert_eq!(first["content"]["html"], "<p>alpha beta</p>");
    let second = items
        .iter()
        .find(|entry| entry["item"]["id"] == seeded.second.to_string())
        .expect("second item");
    assert!(
        second.get("content").is_none(),
        "an item with no stored content has no content key"
    );
}

#[test]
fn markdown_export_writes_safe_files_with_front_matter_and_fallbacks() {
    let home = tempfile::tempdir().expect("tempdir");
    let seeded = seed_home(home.path());
    let (mut settings, token) = config::init(home.path()).expect("config and token");
    settings
        .paired_origins
        .push("https://markdown-secret.example".to_string());
    settings.save(home.path()).expect("save config");
    let token = token.expose().to_string();
    let exports = home.path().join("exports");
    fs::create_dir(&exports).expect("exports directory");
    let dir = exports.join("markdown");

    let output = export_markdown(home.path(), &dir);
    assert_success(&output);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("3 items"), "summary: {stdout}");
    assert!(stdout.contains("3 files"), "summary: {stdout}");
    assert!(stdout.contains("1 section"), "summary: {stdout}");

    let names = directory_names(&dir);
    assert_eq!(names.len(), 3);
    for name in &names {
        assert!(
            Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md")),
            "{name}"
        );
        assert!(name.len() <= 80, "filename exceeds 80 bytes: {name}");
        assert!(!name.contains('/'), "path separator in {name}");
        assert!(!name.contains('\\'), "path separator in {name}");
        assert!(!name.contains(".."), "traversal in {name}");
        let stem = name.strip_suffix(".md").expect("markdown extension");
        let (index, slug) = stem.split_once('-').expect("NNNN-slug");
        assert_eq!(index.len(), 4, "index width in {name}");
        assert!(index.chars().all(|c| c.is_ascii_digit()), "{name}");
        assert!(!slug.is_empty(), "{name}");
        assert!(
            slug.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "unsafe slug in {name}"
        );
    }
    assert!(
        names.iter().any(|name| name.contains("escape-me-a-story")),
        "the traversal-looking title must become a safe slug: {names:?}"
    );

    let documents: Vec<String> = names.iter().map(|name| read(&dir.join(name))).collect();
    for document in &documents {
        assert!(
            !document.contains(&token),
            "the bearer token must never appear in a Markdown export"
        );
        assert!(
            !document.contains("markdown-secret.example"),
            "paired origins must never appear in a Markdown export"
        );
    }

    let first = document_for(&documents, seeded.first);
    assert!(first.starts_with("---\n"));
    assert!(first.contains(&format!("id: \"{}\"", seeded.first)));
    assert!(first.contains("title: \"First item\""));
    assert!(first.contains("section: \"AI\""));
    assert!(first.contains("medium: \"article\""));
    assert!(first.contains("state: \"queued\""));
    assert_eq!(body_of(first), "alpha beta");

    let second = document_for(&documents, seeded.second);
    assert!(second.contains("url: \"https://example.com/second\""));
    assert!(second.contains("section: null"));
    assert!(second.contains("state: \"inbox\""));
    assert_eq!(body_of(second), "https://example.com/second");

    let third = document_for(&documents, seeded.third);
    assert!(third.contains("url: null"));
    assert_eq!(body_of(third), "../Escape/Me: A Story?");

    // A non-empty destination is refused and its contents are untouched.
    let occupied = exports.join("occupied");
    fs::create_dir(&occupied).expect("occupied directory");
    fs::write(occupied.join("keep.txt"), b"keep me").expect("existing file");
    let output = export_markdown(home.path(), &occupied);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not empty"), "stderr: {stderr}");
    assert_eq!(
        directory_names(&occupied),
        ["keep.txt"],
        "a refused export must not add or remove files"
    );
}

#[test]
fn retention_keeps_the_newest_fourteen_and_leaves_unrelated_files() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_home(home.path());
    let store = Store::open(&paths::database_path(home.path())).expect("open store");
    let backups = paths::backups_dir(home.path());
    let base = fixed_now();
    for day in 0..15 {
        store
            .backup_now(&backups, base + Duration::days(day))
            .expect("dated backup");
    }

    fs::write(backups.join("notes.txt"), b"keep me").expect("unrelated file");
    fs::create_dir(backups.join("nested")).expect("unrelated directory");
    let malformed = backups.join("lestuds-2026-13-99.db");
    fs::write(&malformed, b"not a backup").expect("malformed backup name");

    let before = store.list_backups(&backups).expect("list backups");
    assert_eq!(before.len(), 15);
    let oldest = before.first().expect("oldest backup").path.clone();
    let newest = before.last().expect("newest backup").path.clone();

    let removed = store.prune_backups(&backups, 14).expect("prune backups");
    assert_eq!(removed, 1);

    let after = store.list_backups(&backups).expect("list after prune");
    assert_eq!(after.len(), 14);
    assert!(!oldest.exists(), "the oldest matching backup is pruned");
    assert!(newest.exists(), "the newest matching backup survives");
    assert_eq!(
        after.first().map(|backup| &backup.path),
        Some(&before[1].path),
        "pruning removes only the oldest, leaving the newest 14"
    );
    assert_eq!(
        fs::read(backups.join("notes.txt")).expect("unrelated file"),
        b"keep me"
    );
    assert!(backups.join("nested").is_dir(), "a directory is untouched");
    assert!(
        malformed.exists(),
        "a file that only looks like a backup is untouched"
    );
}

#[test]
fn fifteen_cli_backups_keep_the_newest_fourteen() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_home(home.path());
    let backups = paths::backups_dir(home.path());

    let mut created = Vec::with_capacity(15);
    for _ in 0..15 {
        created.push(run_backup(home.path()));
    }

    let store = Store::open(&paths::database_path(home.path())).expect("open store");
    let listed = store.list_backups(&backups).expect("list backups");
    assert_eq!(
        listed.len(),
        DEFAULT_BACKUP_RETENTION,
        "the CLI must prune each run to the newest 14"
    );
    let remaining: std::collections::BTreeSet<PathBuf> =
        listed.iter().map(|backup| backup.path.clone()).collect();
    assert!(
        !remaining.contains(&created[0]),
        "the oldest of fifteen CLI backups must be pruned"
    );
    for path in &created[1..] {
        assert!(
            remaining.contains(path),
            "a newer backup was pruned: {}",
            path.display()
        );
    }
}

#[test]
fn failed_destinations_are_refused_without_leaving_files() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_home(home.path());

    // The backup destination itself is a regular file.
    let backups = paths::backups_dir(home.path());
    fs::write(&backups, b"not a directory").expect("blocking backup path");
    let output = backup(home.path());
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("error: "), "stderr: {stderr}");
    assert_eq!(
        fs::read(&backups).expect("blocking backup path"),
        b"not a directory"
    );
    assert!(
        temporary_names(home.path()).is_empty(),
        "a failed backup leaves no temporary file"
    );

    // A JSON destination whose parent is a regular file.
    let parent = home.path().join("blocking-parent");
    fs::write(&parent, b"keep me").expect("blocking parent");
    let target = parent.join("export.json");
    let output = export_json(home.path(), &target, false);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not a directory"), "stderr: {stderr}");
    assert!(!target.exists());
    assert_eq!(fs::read(&parent).expect("blocking parent"), b"keep me");

    // A Markdown destination that is a regular file.
    let markdown = home.path().join("blocking-markdown");
    fs::write(&markdown, b"keep me").expect("blocking markdown path");
    let output = export_markdown(home.path(), &markdown);
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("not a directory"), "stderr: {stderr}");
    assert_eq!(
        fs::read(&markdown).expect("blocking markdown path"),
        b"keep me"
    );
    assert!(
        temporary_names(home.path()).is_empty(),
        "a failed export leaves no temporary file"
    );
}

#[cfg(unix)]
#[test]
fn unwritable_destinations_leave_nothing() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("tempdir");
    seed_home(home.path());

    let locked = home.path().join("locked");
    fs::create_dir(&locked).expect("locked directory");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).expect("lock directory");

    // Some environments (for example a root test runner) ignore the mode bits.
    if fs::write(locked.join("probe"), b"x").is_ok() {
        let _ = fs::remove_file(locked.join("probe"));
        let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o700));
        return;
    }

    let json = locked.join("export.json");
    let output = export_json(home.path(), &json, false);
    assert_eq!(output.status.code(), Some(1));
    assert!(!json.exists());
    assert!(
        directory_names(&locked).is_empty(),
        "an unwritable JSON parent gains nothing"
    );

    let markdown = locked.join("markdown");
    let output = export_markdown(home.path(), &markdown);
    assert_eq!(output.status.code(), Some(1));
    assert!(!markdown.exists());

    let backups = paths::backups_dir(home.path());
    fs::create_dir(&backups).expect("backups directory");
    fs::set_permissions(&backups, fs::Permissions::from_mode(0o500)).expect("lock backups");
    let output = backup(home.path());
    assert_eq!(output.status.code(), Some(1));
    assert!(
        directory_names(&backups).is_empty(),
        "a failed backup leaves no partial copy"
    );

    fs::set_permissions(&backups, fs::Permissions::from_mode(0o700)).expect("unlock backups");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("unlock directory");
}
