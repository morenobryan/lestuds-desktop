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
use lestuds_core::{ExtractionStatus, ItemId, ItemState};
use lestuds_store::{ItemFilter, Store};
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
    assert!(stdout.contains("failed"), "stdout: {stdout}");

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
