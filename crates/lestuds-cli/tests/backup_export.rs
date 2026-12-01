//! `lestuds export`: JSON and Markdown exports through the CLI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::path::Path;

use assert_cmd::Command;
use lestuds_core::{Item, ItemId, Medium, NewItem, SectionKind, UuidGen};
use lestuds_store::{paths, Content, Store};
use predicates::prelude::*;
use serde_json::Value;
use time::OffsetDateTime;

fn lestuds() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lestuds"))
}

fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("timestamp")
}

fn seed_store(home: &Path) -> (ItemId, ItemId) {
    let mut store = Store::open(&paths::database_path(home)).expect("open store");
    store.migrate().expect("migrate store");
    let now = fixed_now();

    let section = store
        .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
        .expect("section");

    let first = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/first".to_string()),
            title: "First item".to_string(),
            medium: Medium::Article,
            section_id: Some(section.id),
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&first).expect("insert first");
    store
        .put_content(
            first.id,
            &Content {
                html: "<p>alpha beta</p>".to_string(),
                text: "alpha beta".to_string(),
                word_count: 2,
            },
        )
        .expect("content");

    let second = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/second".to_string()),
            title: "Second item".to_string(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&second).expect("insert second");

    (first.id, second.id)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read file")
}

#[test]
fn json_export_prints_a_summary_and_omits_text_by_default() {
    let home = tempfile::tempdir().expect("tempdir");
    let (first, _second) = seed_store(home.path());
    let output = home.path().join("export.json");

    let result = lestuds()
        .args(["export", "--json"])
        .arg(&output)
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");

    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("2 items"), "summary: {stdout}");
    assert!(stdout.contains("1 section"), "summary: {stdout}");
    assert!(stdout.contains("1 file"), "summary: {stdout}");
    assert!(!stdout.contains("1 sections"), "summary: {stdout}");
    assert!(!stdout.contains("1 files"), "summary: {stdout}");

    let document: Value = serde_json::from_str(&read(&output)).expect("parse export");
    assert_eq!(document["format"], "lestuds-export");
    assert_eq!(document["version"], 1);
    let items = document["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    for entry in items {
        assert!(entry.get("content").is_none(), "text must be opt-in");
    }
    let exported = read(&output);
    assert!(!exported.contains("\"token\""));
    assert!(!exported.contains("\"config\""));
    assert!(exported.contains(&first.to_string()));
}

#[test]
fn json_export_include_text_adds_stored_content() {
    let home = tempfile::tempdir().expect("tempdir");
    let (first, _second) = seed_store(home.path());
    let output = home.path().join("export.json");

    let result = lestuds()
        .args(["export", "--json"])
        .arg(&output)
        .arg("--include-text")
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");

    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let document: Value = serde_json::from_str(&read(&output)).expect("parse export");
    let entry = document["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|entry| entry["item"]["id"] == first.to_string())
        .expect("first item");
    assert_eq!(entry["content"]["text"], "alpha beta");
    assert_eq!(entry["content"]["word_count"], 2);
    assert_eq!(entry["content"]["html"], "<p>alpha beta</p>");
}

#[test]
fn markdown_export_creates_one_file_per_item() {
    let home = tempfile::tempdir().expect("tempdir");
    let (_first, second) = seed_store(home.path());
    let output = home.path().join("markdown");

    let result = lestuds()
        .args(["export", "--markdown"])
        .arg(&output)
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");

    assert!(
        result.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("2 items"), "summary: {stdout}");
    assert!(stdout.contains("2 files"), "summary: {stdout}");
    assert!(stdout.contains("1 section"), "summary: {stdout}");

    let files: Vec<String> = fs::read_dir(&output)
        .expect("read markdown directory")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(files.len(), 2);
    assert!(
        files.iter().all(|name| Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))),
        "files: {files:?}"
    );
    assert!(
        files
            .iter()
            .any(|path| read(&output.join(path)).contains(&second.to_string())),
        "the second item must appear in a markdown file"
    );
}

#[test]
fn export_refuses_a_missing_database_without_creating_one() {
    let home = tempfile::tempdir().expect("tempdir");
    let database = paths::database_path(home.path());
    let json = home.path().join("export.json");
    let markdown = home.path().join("markdown");

    for arguments in [
        vec!["export", "--json", json.to_str().expect("utf-8 path")],
        vec![
            "export",
            "--markdown",
            markdown.to_str().expect("utf-8 path"),
        ],
    ] {
        let result = lestuds()
            .args(&arguments)
            .env("LESTUDS_HOME", home.path())
            .output()
            .expect("run export");

        assert_eq!(
            result.status.code(),
            Some(1),
            "arguments {arguments:?} must fail"
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(
            stderr.contains(&format!(
                "no lestuds database at {} (set LESTUDS_HOME?)",
                database.display()
            )),
            "stderr: {stderr}"
        );
        assert_eq!(result.stdout, b"", "a refused export prints nothing");
        assert!(!json.exists(), "no export may be written");
        assert!(!markdown.exists(), "no export directory may be created");
        assert!(!database.exists(), "no empty database may be created");
    }
}

#[test]
fn export_requires_exactly_one_destination() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_store(home.path());

    for arguments in [
        vec!["export"],
        vec!["export", "--json", "a.json", "--markdown", "out"],
    ] {
        let result = lestuds()
            .args(&arguments)
            .env("LESTUDS_HOME", home.path())
            .output()
            .expect("run export");

        assert_eq!(
            result.status.code(),
            Some(1),
            "arguments {arguments:?} must fail"
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.starts_with("error: "), "stderr: {stderr}");
        assert!(
            stderr.contains("exactly one"),
            "the message should explain the destination rule: {stderr}"
        );
    }
}

#[test]
fn include_text_is_rejected_with_markdown() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_store(home.path());
    let output = home.path().join("markdown");

    let result = lestuds()
        .args(["export", "--markdown"])
        .arg(&output)
        .arg("--include-text")
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");

    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("--include-text"), "stderr: {stderr}");
    assert!(stderr.contains("--json"), "stderr: {stderr}");
    assert!(!output.exists(), "nothing may be written on a usage error");
}

#[test]
fn export_fails_on_an_existing_json_destination_and_non_empty_directory() {
    let home = tempfile::tempdir().expect("tempdir");
    seed_store(home.path());

    let json = home.path().join("export.json");
    fs::write(&json, b"keep me").expect("existing export");
    let result = lestuds()
        .args(["export", "--json"])
        .arg(&json)
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(fs::read(&json).expect("existing export"), b"keep me");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.starts_with("error: "), "stderr: {stderr}");

    let markdown = home.path().join("markdown");
    fs::create_dir(&markdown).expect("markdown directory");
    fs::write(markdown.join("keep.txt"), b"keep me").expect("existing file");
    let result = lestuds()
        .args(["export", "--markdown"])
        .arg(&markdown)
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");
    assert_eq!(result.status.code(), Some(1));
    assert_eq!(
        fs::read(markdown.join("keep.txt")).expect("existing file"),
        b"keep me"
    );

    let file_target = home.path().join("markdown-file");
    fs::write(&file_target, b"not a directory").expect("blocking file");
    let result = lestuds()
        .args(["export", "--markdown"])
        .arg(&file_target)
        .env("LESTUDS_HOME", home.path())
        .output()
        .expect("run export");
    assert_eq!(result.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("not a directory"),
        "a regular file target should say so: {stderr}"
    );
    assert!(
        !stderr.contains("not empty"),
        "a regular file is not a non-empty directory: {stderr}"
    );
    assert_eq!(
        fs::read(&file_target).expect("blocking file"),
        b"not a directory"
    );
}

#[test]
fn export_help_lists_both_destinations_and_the_text_flag() {
    lestuds()
        .args(["export", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--json"))
        .stdout(predicate::str::contains("--markdown"))
        .stdout(predicate::str::contains("--include-text"));
}
