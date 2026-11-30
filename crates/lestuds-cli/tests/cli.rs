//! End-to-end tests for `lestuds add`, exercising the binary over a loopback server.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::thread;

use assert_cmd::Command;
use lestuds_core::{
    Clock, ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, SystemClock, UuidGen,
};
use lestuds_store::{Content, ItemFilter, JobKind, JobOutcome, Store};
use predicates::prelude::*;
use tiny_http::{Header, Response, Server};

/// A fixed HTML article served on the loopback interface.
const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Fixture Article</title>
</head>
<body>
  <article>
    <h1>Fixture Article</h1>
    <p>This is the first paragraph of the fixture article, written to be extracted.</p>
    <p>This is the second paragraph, carrying enough words to produce a reading estimate.</p>
  </article>
</body>
</html>"#;

/// Run the `lestuds` binary.
fn lestuds() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lestuds"))
}

/// A fresh, empty data directory for a single invocation.
fn home_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("tempdir")
}

/// Start a loopback-only server whose handler runs for every incoming request.
fn start_server<F>(handler: F) -> (String, Arc<Server>, thread::JoinHandle<()>)
where
    F: Fn(tiny_http::Request) + Send + Sync + 'static,
{
    let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
    let url = format!("http://{}", server.server_addr());
    let cloned = Arc::clone(&server);
    let handle = thread::spawn(move || {
        while let Ok(request) = cloned.recv() {
            handler(request);
        }
    });
    (url, server, handle)
}

fn stop_server(server: &Server, handle: thread::JoinHandle<()>) {
    server.unblock();
    handle.join().expect("server thread joins");
}

/// Start a server that always serves the fixed HTML article with a 200.
fn start_article_server() -> (String, Arc<Server>, thread::JoinHandle<()>) {
    start_server(|request| {
        let content_type =
            Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                .expect("content type header");
        let _ =
            request.respond(Response::from_string(ARTICLE.to_string()).with_header(content_type));
    })
}

/// Start a server that always responds 500.
fn start_failing_server() -> (String, Arc<Server>, thread::JoinHandle<()>) {
    start_server(|request| {
        let _ = request.respond(Response::empty(500));
    })
}

/// The id token printed by a successful `add` (between `added ` and the summary).
fn extract_id(stdout: &str) -> &str {
    stdout
        .trim()
        .strip_prefix("added ")
        .expect("added prefix")
        .split_whitespace()
        .next()
        .expect("id token")
}

/// Open and migrate the database at `home/lestuds.db`.
fn open_store(home: &Path) -> Store {
    let mut store = Store::open(&home.join("lestuds.db")).expect("open store");
    store.migrate().expect("migrate store");
    store
}

#[test]
fn add_help_describes_no_fetch_as_queuing_without_waiting() {
    lestuds()
        .args(["add", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("without waiting for extraction"));
}

#[test]
fn add_prints_the_new_item_id() {
    let (url, server, handle) = start_article_server();
    let dir = home_dir();

    let output = lestuds()
        .args(["add", &url])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("run add");
    stop_server(&server, handle);

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let id = extract_id(&stdout);
    assert!(ItemId::from_str(id).is_ok(), "id {id:?} is not a UUID");
    assert!(stdout.contains(" ok"), "stdout: {stdout}");
}

#[test]
fn add_is_idempotent_for_canonical_duplicates() {
    let (url, server, handle) = start_article_server();
    let dir = home_dir();

    let with_tracking = format!("{url}/a?utm_source=newsletter");
    let plain = format!("{url}/a");

    let first = lestuds()
        .args(["add", &with_tracking])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("first add");
    assert!(
        first.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_stdout = String::from_utf8_lossy(&first.stdout);
    let first_id = extract_id(&first_stdout).to_string();

    let second = lestuds()
        .args(["add", &plain])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("second add");
    stop_server(&server, handle);

    assert!(
        second.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second_stdout = String::from_utf8_lossy(&second.stdout);
    assert!(
        second_stdout.contains("already saved:"),
        "stdout: {second_stdout}"
    );
    assert!(second_stdout.contains(&first_id), "stdout: {second_stdout}");

    let store = open_store(dir.path());
    let page = store
        .list_items(&ItemFilter::default())
        .expect("list items");
    assert_eq!(page.items.len(), 1, "expected exactly one stored row");
}

#[test]
fn add_with_section_queues_directly() {
    let (url, server, handle) = start_article_server();
    let dir = home_dir();

    lestuds()
        .args(["add", "--section", "AI", &format!("{url}/a")])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();
    stop_server(&server, handle);

    let store = open_store(dir.path());
    let sections = store.list_sections().expect("list sections");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].name, "AI");

    let page = store
        .list_items(&ItemFilter::default())
        .expect("list items");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].state, ItemState::Queued);
    assert_eq!(page.items[0].section_id, Some(sections[0].id));
}

#[test]
fn direct_add_section_remembers_the_lane_and_auto_files_later_captures() {
    let (url, server, handle) = start_article_server();
    let dir = home_dir();
    let mut config = lestuds_store::Config::load(dir.path()).expect("config");
    config.auto_file_captures = true;
    config.save(dir.path()).expect("save auto-file");

    lestuds()
        .args(["add", "--section", "  AI  ", &format!("{url}/explicit")])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();
    lestuds()
        .args(["add", &format!("{url}/auto")])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();
    stop_server(&server, handle);

    let store = open_store(dir.path());
    let sections = store.list_sections().expect("sections");
    assert_eq!(sections.len(), 1, "only one lane should exist");
    assert_eq!(sections[0].name, "AI", "the display name is trimmed");
    assert_eq!(
        lestuds_store::Config::load(dir.path())
            .expect("config")
            .default_section_id,
        Some(sections[0].id)
    );

    let items = store
        .list_items(&ItemFilter::default())
        .expect("items")
        .items;
    let explicit = items
        .iter()
        .find(|item| item.url.as_deref() == Some(&format!("{url}/explicit")))
        .expect("explicit capture");
    let auto = items
        .iter()
        .find(|item| item.url.as_deref() == Some(&format!("{url}/auto")))
        .expect("auto capture");
    assert_eq!(explicit.section_id, Some(sections[0].id));
    assert_eq!(auto.section_id, Some(sections[0].id));
    assert_eq!(auto.state, ItemState::Queued);
}

#[test]
fn a_duplicate_direct_add_does_not_create_the_named_section() {
    let dir = home_dir();
    let url = "http://127.0.0.1:1/duplicate";
    lestuds()
        .args(["add", "--no-fetch", url])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();

    lestuds()
        .args(["add", "--no-fetch", "--section", "Ghost", url])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("already saved:"));

    let store = open_store(dir.path());
    assert!(
        store.list_sections().expect("sections").is_empty(),
        "a duplicate must not leave an empty section"
    );
    let items = store
        .list_items(&ItemFilter::default())
        .expect("items")
        .items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].state, ItemState::Inbox);
}

#[test]
fn direct_triage_remembers_the_lane_for_a_later_auto_file_add() {
    let home = home_dir();
    let mut config = lestuds_store::Config::load(home.path()).expect("config");
    config.auto_file_captures = true;
    config.save(home.path()).expect("save auto-file");

    lestuds()
        .args(["add", "--no-fetch", "http://127.0.0.1:1/inbox"])
        .env("LESTUDS_HOME", home.path())
        .assert()
        .success();
    let store = open_store(home.path());
    let id = store
        .list_items(&ItemFilter::default())
        .expect("items")
        .items
        .remove(0)
        .id;
    lestuds()
        .args(["triage", &id.to_string(), "--section", "  Later  "])
        .env("LESTUDS_HOME", home.path())
        .assert()
        .success();

    lestuds()
        .args(["add", "--no-fetch", "http://127.0.0.1:1/later"])
        .env("LESTUDS_HOME", home.path())
        .assert()
        .success();

    let store = open_store(home.path());
    let sections = store.list_sections().expect("sections");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].name, "Later");
    let later = store
        .list_items(&ItemFilter::default())
        .expect("items")
        .items
        .into_iter()
        .find(|item| item.url.as_deref() == Some("http://127.0.0.1:1/later"))
        .expect("later capture");
    assert_eq!(later.section_id, Some(sections[0].id));
}

#[test]
fn add_stores_the_item_even_when_the_fetch_fails() {
    let (url, server, handle) = start_failing_server();
    let dir = home_dir();

    let output = lestuds()
        .args(["add", &format!("{url}/a")])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("run add");
    stop_server(&server, handle);

    // A failed fetch must not fail the capture: the item is saved and the process exits 0.
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("added "), "stdout: {stdout}");
    assert!(
        stdout.trim_end().ends_with("retry scheduled"),
        "stdout: {stdout}"
    );

    let store = open_store(dir.path());
    let page = store
        .list_items(&ItemFilter::default())
        .expect("list items");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].state, ItemState::Inbox);
    // A single failed attempt schedules a retry (30s backoff) rather than
    // dead-lettering, so the stored status is still `pending`.
    assert_eq!(page.items[0].extraction_status, ExtractionStatus::Pending);
}

#[test]
fn add_rejects_a_non_http_url() {
    let dir = home_dir();

    lestuds()
        .args(["add", "javascript:alert(1)"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("unsupported scheme"));
}

#[test]
fn add_with_no_fetch_leaves_extraction_pending() {
    let dir = home_dir();
    let url = "http://127.0.0.1:1/a";

    let output = lestuds()
        .args(["add", "--no-fetch", url])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("run add");

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("added "), "stdout: {stdout}");
    assert!(stdout.contains("pending"), "stdout: {stdout}");

    let store = open_store(dir.path());
    let page = store
        .list_items(&ItemFilter::default())
        .expect("list items");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].extraction_status, ExtractionStatus::Pending);
}

#[test]
fn list_shows_state_section_and_estimate() {
    let dir = home_dir();

    lestuds()
        .args([
            "add",
            "--no-fetch",
            "--section",
            "AI",
            "--est",
            "12",
            "--title",
            "Alpha",
            "http://127.0.0.1:1/alpha",
        ])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();

    lestuds()
        .args(["list"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("queued"))
        .stdout(predicate::str::contains("AI"))
        .stdout(predicate::str::contains("12m"));
}

#[test]
fn list_filters_by_state_and_section() {
    let dir = home_dir();

    lestuds()
        .args([
            "add",
            "--no-fetch",
            "--section",
            "AI",
            "--title",
            "Alpha",
            "http://127.0.0.1:1/alpha",
        ])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();
    lestuds()
        .args([
            "add",
            "--no-fetch",
            "--title",
            "Beta",
            "http://127.0.0.1:1/beta",
        ])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();

    let all = lestuds()
        .args(["list"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("list");
    let all_stdout = String::from_utf8_lossy(&all.stdout);
    assert!(all_stdout.contains("Alpha"), "stdout: {all_stdout}");
    assert!(all_stdout.contains("Beta"), "stdout: {all_stdout}");

    let inbox = lestuds()
        .args(["list", "--state", "inbox"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("list inbox");
    let inbox_stdout = String::from_utf8_lossy(&inbox.stdout);
    assert!(inbox_stdout.contains("Beta"), "stdout: {inbox_stdout}");
    assert!(!inbox_stdout.contains("Alpha"), "stdout: {inbox_stdout}");

    let ai = lestuds()
        .args(["list", "--state", "queued", "--section", "AI"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("list ai");
    let ai_stdout = String::from_utf8_lossy(&ai.stdout);
    assert!(ai_stdout.contains("Alpha"), "stdout: {ai_stdout}");
    assert!(ai_stdout.contains("AI"), "stdout: {ai_stdout}");
    assert!(!ai_stdout.contains("Beta"), "stdout: {ai_stdout}");
}

#[test]
fn list_unknown_section_errors() {
    let dir = home_dir();

    lestuds()
        .args(["list", "--section", "Nope"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("Nope"));
}

#[test]
fn search_prints_snippet_with_brackets() {
    let dir = home_dir();
    let store = open_store(dir.path());

    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "Shape article".to_string(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        SystemClock.now(),
    )
    .expect("build item");
    store.insert_item(&item).expect("insert");
    store
        .put_content(
            item.id,
            &Content {
                html: "<p>shape of the moment</p>".to_string(),
                text: "shape of the moment".to_string(),
                word_count: 4,
            },
        )
        .expect("content");
    drop(store);

    lestuds()
        .args(["search", "shape"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("[shape]"));
}

#[test]
fn search_prints_no_matches_when_empty() {
    let dir = home_dir();

    lestuds()
        .args(["search", "nothing"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("no matches"));
}

#[test]
fn triage_moves_an_inbox_item_into_a_lane() {
    let dir = home_dir();

    let added = lestuds()
        .args(["add", "--no-fetch", "http://127.0.0.1:1/triage"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("add");
    let stdout = String::from_utf8_lossy(&added.stdout);
    let id = extract_id(&stdout).to_string();

    lestuds()
        .args(["triage", &id, "--section", "AI", "--est", "9"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();

    lestuds()
        .args(["list", "--state", "queued", "--section", "AI"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("queued"))
        .stdout(predicate::str::contains("AI"))
        .stdout(predicate::str::contains("9m"));
}

#[test]
fn triage_creates_the_section_when_missing() {
    let dir = home_dir();

    let added = lestuds()
        .args(["add", "--no-fetch", "http://127.0.0.1:1/newsection"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("add");
    let stdout = String::from_utf8_lossy(&added.stdout);
    let id = extract_id(&stdout).to_string();

    lestuds()
        .args(["triage", &id, "--section", "Fresh Lane"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();

    let store = open_store(dir.path());
    let sections = store.list_sections().expect("sections");
    assert!(sections.iter().any(|s| s.name == "Fresh Lane"));
}

#[test]
fn triage_rejects_a_done_item() {
    let dir = home_dir();
    let store = open_store(dir.path());

    let mut ids = UuidGen;
    let section = store
        .ensure_section("AI", &mut ids, SystemClock.now())
        .expect("section");

    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "Already done".to_string(),
            medium: Medium::Project,
            section_id: Some(section.id),
            est_minutes: None,
        },
        SystemClock.now(),
    )
    .expect("item");
    item.state = ItemState::Done;
    store.insert_item(&item).expect("insert");
    let id = item.id.to_string();
    drop(store);

    lestuds()
        .args(["triage", &id, "--section", "AI"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("inbox"));
}

#[test]
fn unknown_id_reports_not_found() {
    let dir = home_dir();
    let missing = "00000000-0000-0000-0000-000000000000";

    lestuds()
        .args(["triage", missing, "--section", "AI"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains(missing));
}

fn cli(home: &Path) -> Command {
    let mut command = lestuds();
    command.env("LESTUDS_HOME", home);
    command
}

#[test]
fn add_reports_new_item_retry_even_if_older_work_succeeded() {
    let dir = home_dir();
    let (good_url, good, good_handle) = start_article_server();
    let (bad_url, bad, bad_handle) = start_failing_server();
    cli(dir.path())
        .args(["add", "--no-fetch", &good_url])
        .assert()
        .success();
    let output = cli(dir.path())
        .args(["add", &bad_url])
        .output()
        .expect("add");
    stop_server(&good, good_handle);
    stop_server(&bad, bad_handle);

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.trim_end().ends_with("retry scheduled"), "{stdout}");
    let store = open_store(dir.path());
    let items = store
        .list_items(&ItemFilter::default())
        .expect("items")
        .items;
    assert!(items
        .iter()
        .any(|item| item.extraction_status == ExtractionStatus::Ok));
    let id = ItemId::from_str(extract_id(&stdout)).expect("id");
    assert_eq!(
        store.get_item(id).unwrap().unwrap().extraction_status,
        ExtractionStatus::Pending
    );
}

#[test]
fn add_reports_manual_separately_from_extracted() {
    let dir = home_dir();
    cli(dir.path())
        .args(["add", "--medium", "book", "http://127.0.0.1:1/book"])
        .assert()
        .success()
        .stdout(predicate::str::contains(" manual"));
    let items = open_store(dir.path())
        .list_items(&ItemFilter::default())
        .unwrap()
        .items;
    assert_eq!(items[0].extraction_status, ExtractionStatus::Manual);
}

#[test]
fn duplicate_with_fetch_drains_existing_work_without_enqueuing_again() {
    let dir = home_dir();
    let (url, server, handle) = start_article_server();
    cli(dir.path())
        .args(["add", "--no-fetch", &url])
        .assert()
        .success();
    cli(dir.path())
        .args(["add", &url])
        .assert()
        .success()
        .stdout(predicate::str::contains("already saved:"));
    stop_server(&server, handle);
    let store = open_store(dir.path());
    let items = store.list_items(&ItemFilter::default()).unwrap().items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].extraction_status, ExtractionStatus::Ok);
    let jobs: i64 = store
        .with_reader(|conn| conn.query_row("SELECT count(*) FROM jobs", [], |row| row.get(0)))
        .unwrap();
    assert_eq!(jobs, 0);
}

#[test]
fn duplicate_recovers_missing_or_dead_extraction_jobs() {
    let dir = home_dir();
    let (url, server, handle) = start_article_server();
    let store = open_store(dir.path());
    for recovery in ["missing", "dead"] {
        let url = format!("{url}/{recovery}");
        let output = cli(dir.path())
            .args(["add", "--no-fetch", &url])
            .output()
            .unwrap();
        assert!(output.status.success());
        let id = ItemId::from_str(extract_id(&String::from_utf8_lossy(&output.stdout))).unwrap();
        let now = SystemClock.now();
        let job = store.claim_job(now).unwrap().unwrap();
        assert_eq!(job.item_id, Some(id));
        if recovery == "dead" {
            for attempt in 1..=3 {
                store.fail_job(job.id, "previous error", now, 3).unwrap();
                let expected = if attempt < 3 {
                    ExtractionStatus::Pending
                } else {
                    ExtractionStatus::Failed
                };
                assert_eq!(
                    store.get_item(id).unwrap().unwrap().extraction_status,
                    expected
                );
            }
        } else {
            store.complete_job(job.id).unwrap();
        }
        cli(dir.path())
            .args(["add", &url])
            .assert()
            .success()
            .stdout(predicate::str::contains("already saved:"));
        assert_eq!(
            store.get_item(id).unwrap().unwrap().extraction_status,
            ExtractionStatus::Ok,
            "{recovery}"
        );
    }
    stop_server(&server, handle);
}

#[test]
fn duplicate_keeps_a_leased_or_delayed_retry_job() {
    let dir = home_dir();
    let url = "http://127.0.0.1:1/active";
    cli(dir.path())
        .args(["add", "--no-fetch", url])
        .assert()
        .success();
    let store = open_store(dir.path());
    let now = SystemClock.now();
    let job = store.claim_job(now).unwrap().unwrap();
    assert_eq!(job.kind, JobKind::Extract);
    cli(dir.path()).args(["add", url]).assert().success();
    assert!(store.claim_job(now).unwrap().is_none());
    let JobOutcome::Retried { run_after } = store.fail_job(job.id, "transient", now, 3).unwrap()
    else {
        panic!("first failure must be retried");
    };
    cli(dir.path()).args(["add", url]).assert().success();
    let count: i64 = store
        .with_reader(|conn| conn.query_row("SELECT count(*) FROM jobs", [], |row| row.get(0)))
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(store.claim_job(run_after).unwrap().unwrap().attempts, 1);
}

#[test]
fn capture_rolls_back_item_and_fts_when_enqueue_fails() {
    let dir = home_dir();
    let store = open_store(dir.path());
    // Inject an actual SQLite failure at the enqueue boundary.
    store.with_reader(|conn| conn.execute_batch(
        "CREATE TRIGGER reject_enqueue BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT, 'enqueue blocked'); END;"
    )).unwrap();
    cli(dir.path())
        .args(["add", "--no-fetch", "http://127.0.0.1:1/atomic"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("enqueue blocked"));
    let count: i64 = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT (SELECT count(*) FROM items) + (SELECT count(*) FROM item_fts)",
                [],
                |row| row.get(0),
            )
        })
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn direct_adds_and_triage_append_in_queued_priority_order() {
    let dir = home_dir();
    for title in ["first", "second"] {
        cli(dir.path())
            .args([
                "add",
                "--no-fetch",
                "--section",
                "Lane",
                "--est",
                "9",
                "--title",
                title,
                &format!("http://127.0.0.1:1/{title}"),
            ])
            .assert()
            .success();
    }
    let store = open_store(dir.path());
    let section = store.list_sections().unwrap()[0].id;
    let lane = store.lane_items(section).unwrap();
    assert_eq!(lane[0].title, "first");
    assert_eq!(lane[1].title, "second");
    assert!(lane[0].priority < lane[1].priority);
    let output = cli(dir.path())
        .args([
            "add",
            "--no-fetch",
            "--title",
            "third",
            "http://127.0.0.1:1/third",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let id = extract_id(&String::from_utf8_lossy(&output.stdout)).to_string();
    cli(dir.path())
        .args(["triage", &id, "--section", "Lane", "--est", "9"])
        .assert()
        .success();
    let lane = store.lane_items(section).unwrap();
    assert_eq!(lane[2].title, "third");
    assert!(lane[1].priority < lane[2].priority);
}

#[test]
fn appending_after_finite_extreme_renumbers_and_retries() {
    let dir = home_dir();
    cli(dir.path())
        .args([
            "add",
            "--no-fetch",
            "--section",
            "Lane",
            "--title",
            "old",
            "http://127.0.0.1:1/old",
        ])
        .assert()
        .success();
    let store = open_store(dir.path());
    let section = store.list_sections().unwrap()[0].id;
    let mut old = store.lane_items(section).unwrap().remove(0);
    old.priority = f64::MAX;
    store.update_item(&old).unwrap();
    cli(dir.path())
        .args([
            "add",
            "--no-fetch",
            "--section",
            "Lane",
            "--title",
            "new",
            "http://127.0.0.1:1/new",
        ])
        .assert()
        .success();
    let lane = store.lane_items(section).unwrap();
    assert_eq!(lane[0].id, old.id);
    assert_eq!(lane[1].title, "new");
    assert!(lane[0].priority < lane[1].priority);
    assert!(lane[1].priority.is_finite());
}

#[test]
fn triage_accepts_printed_prefix_and_reports_unknown_or_ambiguous_prefixes() {
    let dir = home_dir();
    let store = open_store(dir.path());
    for id in [
        "12345678-0000-0000-0000-000000000001",
        "12345678-0000-0000-0000-000000000002",
        "abcdef00-0000-0000-0000-000000000001",
        "abcdef01-0000-0000-0000-000000000001",
    ] {
        let item = Item::new(
            ItemId::from_str(id).unwrap(),
            NewItem {
                url: None,
                title: id.to_string(),
                medium: Medium::Project,
                section_id: None,
                est_minutes: None,
            },
            SystemClock.now(),
        )
        .unwrap();
        store.insert_item(&item).unwrap();
    }
    let output = cli(dir.path())
        .args(["list", "--state", "inbox"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let prefix = stdout
        .lines()
        .find(|line| line.starts_with("abcdef00"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    cli(dir.path())
        .args(["triage", prefix, "--section", "Lane"])
        .assert()
        .success();
    cli(dir.path())
        .args(["triage", "ABCDEF01-", "--section", "Lane"])
        .assert()
        .success();
    cli(dir.path())
        .args(["triage", "deadbeef", "--section", "Lane"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no item").and(predicate::str::contains("deadbeef")));
    cli(dir.path())
        .args(["triage", "12345678", "--section", "Lane"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("ambiguous"));
}

#[test]
fn unusable_data_directory_does_not_fall_back_to_current_directory() {
    let dir = home_dir();
    for home in [None, Some(""), Some("relative")] {
        let mut command = lestuds();
        command
            .current_dir(dir.path())
            .env_remove("LESTUDS_HOME")
            .env_remove("HOME")
            .arg("list");
        if let Some(home) = home {
            command.env("HOME", home);
        }
        command
            .assert()
            .failure()
            .stderr(predicate::str::contains("HOME"));
    }
    lestuds()
        .current_dir(dir.path())
        .env("LESTUDS_HOME", "")
        .arg("list")
        .assert()
        .failure()
        .stderr(predicate::str::contains("LESTUDS_HOME"));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}
