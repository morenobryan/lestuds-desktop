//! Integration tests for JSON and Markdown exports.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use lestuds_core::{Item, ItemId, Medium, NewItem, SectionKind, UuidGen};
use lestuds_store::{Content, ExportOptions, ExportSummary, Store, StoreError};
use serde_json::Value;
use time::OffsetDateTime;

fn migrated_store(path: &Path) -> Store {
    let mut store = Store::open(path).expect("open");
    store.migrate().expect("migrate");
    store
}

fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("timestamp")
}

fn insert_item(
    store: &Store,
    title: &str,
    url: Option<&str>,
    section_id: Option<lestuds_core::SectionId>,
    now: OffsetDateTime,
) -> ItemId {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_string),
            title: title.to_string(),
            medium: Medium::Project,
            section_id,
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

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read directory")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read export")
}

fn export_items(document: &Value) -> &[Value] {
    document
        .get("items")
        .and_then(Value::as_array)
        .expect("items array")
}

fn item_id(entry: &Value) -> String {
    entry["item"]["id"]
        .as_str()
        .expect("item id string")
        .to_string()
}

fn markdown_file_for(dir: &Path, id: ItemId) -> PathBuf {
    let needle = format!("id: \"{id}\"");
    fs::read_dir(dir)
        .expect("read markdown directory")
        .map(|entry| entry.expect("entry").path())
        .find(|path| path.is_file() && read(path).contains(&needle))
        .unwrap_or_else(|| panic!("no markdown file for {id} in {}", dir.display()))
}

#[test]
fn json_export_has_format_counts_sections_and_items_without_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    let ai = store
        .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
        .expect("section");
    let news = store
        .insert_section_with_kind("News", SectionKind::FastMoving, &UuidGen)
        .expect("section");

    let first = insert_item(
        &store,
        "First note",
        Some("https://example.com/first"),
        Some(ai.id),
        now,
    );
    let second = insert_item(&store, "Second note", None, Some(news.id), now);
    let third = insert_item(
        &store,
        "Third note",
        Some("https://example.com/third"),
        None,
        now,
    );
    store
        .put_content(first, &content("alpha beta gamma"))
        .expect("content");

    let output = dir.path().join("out");
    fs::create_dir(&output).expect("output directory");
    let path = output.join("export.json");

    let summary = store
        .export_json(&path, ExportOptions::default(), now)
        .expect("json export");

    assert_eq!(
        summary,
        ExportSummary {
            sections: 2,
            items: 3,
            files: 1,
        }
    );

    let text = read(&path);
    let document: Value = serde_json::from_str(&text).expect("parse export");
    assert_eq!(document["format"], "lestuds-export");
    assert_eq!(document["version"], 1);
    assert!(document["exported_at"].is_string());
    assert_eq!(document["sections"].as_array().expect("sections").len(), 2);

    let items = export_items(&document);
    assert_eq!(items.len(), 3);
    for entry in items {
        assert!(entry.get("item").is_some(), "every entry wraps an item");
        assert!(
            entry.get("content").is_none(),
            "text is opt-in and must be absent by default"
        );
    }

    let ids: Vec<String> = items.iter().map(item_id).collect();
    let unique: BTreeSet<&String> = ids.iter().collect();
    assert_eq!(unique.len(), 3, "each item appears exactly once");
    // Items stream in `list_items` keyset order: newest `updated_at` first,
    // then descending id. These three share one timestamp.
    let mut expected = ids.clone();
    expected.sort();
    expected.reverse();
    assert_eq!(ids, expected, "items keep the documented keyset order");

    assert!(!text.contains("\"token\""), "no token may be exported");
    assert!(!text.contains("\"config\""), "no config may be exported");

    // The same snapshot and clock must produce byte-identical output.
    let second_path = output.join("export-again.json");
    store
        .export_json(&second_path, ExportOptions::default(), now)
        .expect("second json export");
    assert_eq!(text, read(&second_path));

    // The three identifiers survive a parse-back unchanged.
    let parsed_ids: BTreeSet<String> = items.iter().map(item_id).collect();
    for id in [first, second, third] {
        assert!(parsed_ids.contains(&id.to_string()), "missing {id}");
    }
}

#[test]
fn json_export_includes_content_only_with_include_text() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    let with_text = insert_item(&store, "With text", None, None, now);
    let without_text = insert_item(&store, "Without text", None, None, now);
    store
        .put_content(with_text, &content("stored words here"))
        .expect("content");

    let output = dir.path().join("out");
    fs::create_dir(&output).expect("output directory");

    let plain = output.join("plain.json");
    store
        .export_json(&plain, ExportOptions::default(), now)
        .expect("plain export");
    let plain_document: Value = serde_json::from_str(&read(&plain)).expect("parse plain");
    for entry in export_items(&plain_document) {
        assert!(entry.get("content").is_none());
    }

    let full = output.join("full.json");
    store
        .export_json(&full, ExportOptions { include_text: true }, now)
        .expect("full export");
    let full_document: Value = serde_json::from_str(&read(&full)).expect("parse full");
    let items = export_items(&full_document);

    let with_content = items
        .iter()
        .find(|entry| item_id(entry) == with_text.to_string())
        .expect("item with content");
    let content = with_content.get("content").expect("content object");
    assert_eq!(content["html"], "<p>stored words here</p>");
    assert_eq!(content["text"], "stored words here");
    assert_eq!(content["word_count"], 3);

    let without_content = items
        .iter()
        .find(|entry| item_id(entry) == without_text.to_string())
        .expect("item without content");
    assert!(
        without_content.get("content").is_none(),
        "an item with no stored content has no content object"
    );
}

#[test]
fn json_export_refuses_an_existing_file_and_leaves_it_unchanged() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let output = dir.path().join("out");
    fs::create_dir(&output).expect("output directory");
    let path = output.join("export.json");
    fs::write(&path, b"existing export").expect("existing file");

    let error = store
        .export_json(&path, ExportOptions::default(), fixed_now())
        .expect_err("an existing destination must be refused");

    assert!(matches!(error, StoreError::ExportExists(_)));
    assert_eq!(
        fs::read(&path).expect("read existing"),
        b"existing export",
        "the existing destination must not be overwritten"
    );
    assert_eq!(
        names(&output),
        vec!["export.json".to_string()],
        "no temporary or partial file may be left behind"
    );
}

#[test]
fn json_export_requires_an_existing_parent_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let path = dir.path().join("missing").join("export.json");

    let error = store
        .export_json(&path, ExportOptions::default(), fixed_now())
        .expect_err("a missing parent must be refused");
    assert!(
        error.to_string().contains("does not exist"),
        "a missing parent should be described as missing: {error}"
    );

    assert!(!path.exists());
    assert!(!dir.path().join("missing").exists());
}

#[test]
fn json_export_reports_a_parent_file_as_not_a_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let parent = dir.path().join("parent-file");
    fs::write(&parent, b"not a directory").expect("parent file");
    let path = parent.join("export.json");

    let error = store
        .export_json(&path, ExportOptions::default(), fixed_now())
        .expect_err("a parent file must be refused");

    assert!(
        matches!(error, StoreError::ExportNotDirectory(_)),
        "unexpected error: {error}"
    );
    let message = error.to_string();
    assert!(
        message.contains("not a directory"),
        "the message should name the real problem: {message}"
    );
    assert!(
        !message.contains("does not exist"),
        "a file that exists must not be reported as missing: {message}"
    );
    assert_eq!(fs::read(&parent).expect("parent file"), b"not a directory");
}

#[test]
fn json_export_reads_every_keyset_page() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    // More than the store's 500-row page cap, all sharing one timestamp so the
    // keyset cursor (updated_at, id) has to do the work.
    for index in 0..501_u32 {
        insert_item(&store, &format!("Note {index:03}"), None, None, now);
    }

    let output = dir.path().join("out");
    fs::create_dir(&output).expect("output directory");
    let path = output.join("export.json");
    let summary = store
        .export_json(&path, ExportOptions::default(), now)
        .expect("json export");

    assert_eq!(summary.items, 501);
    let document: Value = serde_json::from_str(&read(&path)).expect("parse export");
    let items = export_items(&document);
    assert_eq!(items.len(), 501);
    let unique: BTreeSet<String> = items.iter().map(item_id).collect();
    assert_eq!(unique.len(), 501, "every page contributes distinct items");
}

#[test]
fn markdown_export_writes_front_matter_and_content_or_fallback_bodies() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    let ai = store
        .insert_section_with_kind("AI Fundamentals", SectionKind::Evergreen, &UuidGen)
        .expect("section");

    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/with-text".to_string()),
            title: "With text".to_string(),
            medium: Medium::Article,
            section_id: Some(ai.id),
            est_minutes: Some(9),
        },
        now,
    )
    .expect("item");
    item.progress = 0.42;
    store.insert_item(&item).expect("insert");
    store
        .put_content(item.id, &content("the stored body text"))
        .expect("content");

    let url_only = insert_item(
        &store,
        "URL only",
        Some("https://example.com/fallback"),
        None,
        now,
    );
    let title_only = insert_item(&store, "Title only", None, None, now);

    let output = dir.path().join("markdown");
    let summary = store
        .export_markdown(&output, ExportOptions::default())
        .expect("markdown export");

    assert_eq!(
        summary,
        ExportSummary {
            sections: 1,
            items: 3,
            files: 3,
        }
    );
    assert_eq!(names(&output).len(), 3);

    let text = read(&markdown_file_for(&output, item.id));
    assert!(text.contains(&format!("id: \"{}\"", item.id)));
    assert!(text.contains("url: \"https://example.com/with-text\""));
    assert!(text.contains("title: \"With text\""));
    assert!(text.contains("medium: \"article\""));
    assert!(text.contains("section: \"AI Fundamentals\""));
    assert!(text.contains("state: \"queued\""));
    assert!(text.contains("est_minutes: 9"));
    assert!(text.contains("progress: 0.42"));
    assert!(text.contains("added_at: \"2027-01-15T"));
    let body = text
        .splitn(3, "---\n")
        .nth(2)
        .expect("front matter and body");
    assert_eq!(body.trim(), "the stored body text");

    let fallback = read(&markdown_file_for(&output, url_only));
    let body = fallback
        .splitn(3, "---\n")
        .nth(2)
        .expect("front matter and body");
    assert_eq!(body.trim(), "https://example.com/fallback");

    let manual = read(&markdown_file_for(&output, title_only));
    let body = manual
        .splitn(3, "---\n")
        .nth(2)
        .expect("front matter and body");
    assert_eq!(body.trim(), "Title only");
}

#[test]
fn markdown_filenames_are_sanitized_bounded_and_unique() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    let titles = [
        "../../etc/passwd",
        "../../etc/passwd",
        "A very long title that should be truncated before it can cause trouble on disk because filenames have a limit and we must stay under it",
        "!!!",
    ];
    let mut ids = Vec::new();
    for title in titles {
        ids.push(insert_item(&store, title, None, None, now));
    }

    let output = dir.path().join("markdown");
    store
        .export_markdown(&output, ExportOptions::default())
        .expect("markdown export");

    let entries = names(&output);
    assert_eq!(entries.len(), titles.len());
    for name in &entries {
        assert!(
            Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
                && name.len() <= 80,
            "unexpected length for {name:?}"
        );
        assert!(
            name.chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '.'),
            "unexpected characters in {name:?}"
        );
        assert!(
            !name.contains('/') && !name.contains('\\'),
            "no path separators"
        );
        assert!(!name.contains(".."), "no traversal segment");
        let path = output.join(name);
        assert!(path.is_file(), "{name} must be a regular file");
        assert_eq!(path.parent(), Some(output.as_path()));
    }

    let unique: BTreeSet<&String> = entries.iter().collect();
    assert_eq!(unique.len(), entries.len(), "filenames must be unique");

    // Every item still has exactly one file, even the duplicate titles.
    for id in &ids {
        assert!(markdown_file_for(&output, *id).is_file());
    }
}

#[test]
fn markdown_export_refuses_a_non_empty_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    insert_item(&store, "Note", None, None, fixed_now());

    let output = dir.path().join("markdown");
    fs::create_dir(&output).expect("output directory");
    fs::write(output.join("keep.txt"), b"keep me").expect("existing file");

    let error = store
        .export_markdown(&output, ExportOptions::default())
        .expect_err("a non-empty directory must be refused");

    assert!(matches!(error, StoreError::ExportDirectoryNotEmpty(_)));
    assert_eq!(
        names(&output),
        vec!["keep.txt".to_string()],
        "the existing directory must be untouched"
    );
}

#[test]
fn markdown_export_reports_a_regular_file_as_not_a_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    insert_item(&store, "Note", None, None, fixed_now());

    let output = dir.path().join("not-a-directory");
    fs::write(&output, b"not a directory").expect("blocking file");

    let error = store
        .export_markdown(&output, ExportOptions::default())
        .expect_err("a regular file must be refused");

    assert!(
        matches!(error, StoreError::ExportNotDirectory(_)),
        "unexpected error: {error}"
    );
    let message = error.to_string();
    assert!(
        message.contains("not a directory"),
        "the message should name the real problem: {message}"
    );
    assert!(
        !message.contains("not empty"),
        "an existing file is not an empty directory: {message}"
    );
    assert_eq!(
        fs::read(&output).expect("blocking file"),
        b"not a directory"
    );
}

#[test]
fn markdown_export_creates_a_missing_target_directory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    insert_item(&store, "Note", None, None, fixed_now());

    let output = dir.path().join("nested").join("markdown");
    let summary = store
        .export_markdown(&output, ExportOptions::default())
        .expect("markdown export");

    assert!(output.is_dir());
    assert_eq!(summary.items, 1);
    assert_eq!(summary.files, 1);
    assert_eq!(names(&output).len(), 1);
}

#[test]
fn markdown_front_matter_escapes_quotes_backslashes_and_controls() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = migrated_store(&dir.path().join("t.db"));
    let now = fixed_now();

    let section_name = "Sec \"q\" \\ b\nl\r\t\u{0001}";
    let section = store
        .insert_section_with_kind(section_name, SectionKind::Evergreen, &UuidGen)
        .expect("section");
    let title = "He said \"hi\" \\ and\nnext\r\t\u{0001}";
    let id = insert_item(&store, title, None, Some(section.id), now);
    store
        .put_content(id, &content("body line"))
        .expect("content");

    let output = dir.path().join("markdown");
    store
        .export_markdown(&output, ExportOptions::default())
        .expect("markdown export");

    let text = read(&markdown_file_for(&output, id));
    let front = text.split("---\n").nth(1).expect("front matter block");
    let lines: Vec<&str> = front.lines().collect();
    assert_eq!(
        lines.len(),
        9,
        "escaped values must not introduce raw line breaks: {lines:?}"
    );

    let expected_title = "title: \"He said \\\"hi\\\" \\\\ and\\nnext\\r\\t\\u0001\"";
    let expected_section = "section: \"Sec \\\"q\\\" \\\\ b\\nl\\r\\t\\u0001\"";
    assert!(
        text.contains(expected_title),
        "title escapes: {}",
        lines.join(" | ")
    );
    assert!(
        text.contains(expected_section),
        "section escapes: {}",
        lines.join(" | ")
    );

    // Every value is emitted as a JSON-compatible YAML scalar; parse each one
    // back so the front matter is proven to be well-formed, not just pretty.
    for line in &lines {
        let (key, value) = line.split_once(": ").expect("key: value");
        let parsed: Value = serde_json::from_str(value)
            .unwrap_or_else(|error| panic!("{key} is not a parseable scalar: {value:?}: {error}"));
        if key == "title" {
            assert_eq!(parsed.as_str(), Some(title));
        }
        if key == "section" {
            assert_eq!(parsed.as_str(), Some(section_name));
        }
    }
}
