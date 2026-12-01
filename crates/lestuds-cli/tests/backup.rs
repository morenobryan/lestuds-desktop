//! `lestuds backup`: verified copy, retention and actionable failures.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::path::PathBuf;

use assert_cmd::Command;
use lestuds_store::{paths, Store, DEFAULT_BACKUP_RETENTION};
use predicates::prelude::*;
use rusqlite::{Connection, OpenFlags};
use time::{Date, Duration};

fn lestuds() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lestuds"))
}

fn seed_store(home: &Path) {
    let mut store = Store::open(&paths::database_path(home)).expect("open store");
    store.migrate().expect("migrate store");
}

fn backup_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read backups")
        .filter_map(|entry| {
            let name = entry.expect("entry").file_name();
            let name = name.to_string_lossy().into_owned();
            (name.starts_with("lestuds-")
                && Path::new(&name)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("db")))
            .then_some(name)
        })
        .collect();
    names.sort();
    names
}

fn old_backup_name(date: Date) -> String {
    format!(
        "lestuds-{:04}-{:02}-{:02}.db",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

#[test]
fn backup_refuses_a_missing_database_without_creating_one() {
    let home = tempfile::tempdir().expect("tempdir");
    let database = paths::database_path(home.path());

    let output = lestuds()
        .arg("backup")
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run backup");

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "no lestuds database at {} (set LESTUDS_HOME?)",
            database.display()
        )),
        "stderr: {stderr}"
    );
    assert!(output.stdout.is_empty(), "a refused backup prints nothing");
    assert!(!database.exists(), "no empty database may be created");
    assert!(
        !paths::backups_dir(home.path()).exists(),
        "no backup directory may be created"
    );
}

#[test]
fn backup_prints_a_verified_path_and_prunes_to_the_default_retention() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_store(home.path());
    let backups = home.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    // Fifteen older days leave one backup over the retention limit after today.
    let first = Date::from_calendar_date(2020, time::Month::January, 1).expect("date");
    let mut old_names = Vec::new();
    for offset in 0..15 {
        let name = old_backup_name(first + Duration::days(offset));
        fs::write(backups.join(&name), b"placeholder").expect("old backup");
        old_names.push(name);
    }

    let output = lestuds()
        .arg("backup")
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run backup");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let printed = stdout.trim();
    let path = Path::new(printed);
    assert!(
        path.starts_with(&backups),
        "the printed path {printed:?} must be inside {}",
        backups.display()
    );
    assert!(path.is_file(), "the printed backup does not exist");
    assert!(
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("lestuds-")),
        "unexpected name: {printed}"
    );

    // Open read-only so verification never creates WAL/SHM sidecars in the
    // backup directory or changes the copy.
    let copy = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .expect("open the printed backup read-only");
    let version: i64 = copy
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("schema version");
    let live = Store::open(&paths::database_path(home.path())).expect("open live store");
    assert_eq!(version, live.schema_version().expect("schema version"));

    let names = backup_names(&backups);
    assert_eq!(names.len(), DEFAULT_BACKUP_RETENTION);
    assert!(
        !names.contains(&old_names[0]) && !names.contains(&old_names[1]),
        "the two oldest backups should be pruned: {names:?}"
    );
}

#[test]
fn backup_failure_prints_the_display_error_and_exits_one() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_store(home.path());
    // A regular file where the backup directory belongs makes the mkdir fail.
    fs::write(home.path().join("backups"), b"not a directory").expect("blocking file");

    let output = lestuds()
        .arg("backup")
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run backup");

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.starts_with("error: "), "stderr: {stderr}");
    assert!(
        stderr.contains("back up"),
        "the failure context should say the backup failed: {stderr}"
    );
    assert!(
        stderr.contains("io:"),
        "the store error Display should be shown, not Debug: {stderr}"
    );
    assert!(
        !stderr.contains("StoreError"),
        "the error should use Display, not Debug: {stderr}"
    );
    assert!(
        output.stdout.is_empty(),
        "a failed backup must not print a path"
    );
}

#[test]
fn backup_help_describes_the_default_directory() {
    lestuds()
        .args(["backup", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("backups"));
}

#[cfg(target_os = "macos")]
struct ImmutableFile(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for ImmutableFile {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/usr/bin/chflags")
            .arg("nouchg")
            .arg(&self.0)
            .status();
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_prune_failure_prints_a_warning_but_still_succeeds() {
    // `chflags uchg` does not stop root from unlinking, so this test cannot force
    // the failure when the suite runs as root.
    let is_root = std::process::Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .is_some_and(|uid| uid.trim() == "0");
    if is_root {
        return;
    }

    let home = tempfile::tempdir().expect("tempdir");
    seed_store(home.path());
    let backups = home.path().join("backups");
    fs::create_dir_all(&backups).expect("backups dir");

    let first = Date::from_calendar_date(2020, time::Month::January, 1).expect("date");
    let mut old_names = Vec::new();
    for offset in 0..15 {
        let name = old_backup_name(first + Duration::days(offset));
        fs::write(backups.join(&name), b"placeholder").expect("old backup");
        old_names.push(name);
    }
    // The second-oldest is the first one pruning cannot delete, so the oldest is
    // removed (a partial count of 1) before the failure.
    let oldest = backups.join(&old_names[0]);
    let blocked = backups.join(&old_names[1]);
    let status = std::process::Command::new("/usr/bin/chflags")
        .arg("uchg")
        .arg(&blocked)
        .status()
        .expect("run chflags");
    assert!(
        status.success(),
        "chflags could not make the second-oldest backup immutable"
    );
    let _restore = ImmutableFile(blocked.clone());

    let output = lestuds()
        .arg("backup")
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run backup");

    assert!(
        output.status.success(),
        "a prune warning must not fail the command; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let printed = stdout.trim();
    assert!(
        Path::new(printed).is_file(),
        "path was not printed: {stdout:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("warning: prune failed after removing 1 old backup:"),
        "the partial prune count must be reported: {stderr}"
    );
    assert!(
        !oldest.exists(),
        "the removable oldest backup should have been pruned"
    );
    assert!(
        blocked.is_file(),
        "the undeletable old backup should still be present"
    );
}
