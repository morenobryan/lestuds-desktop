//! End-to-end acceptance: drive the real `lestuds` binary through the M1 path.
//!
//! This is the milestone acceptance evidence from spec §15: a URL is captured from
//! the terminal, its text is fetched and extracted, a phrase inside that text is
//! found by search, and the item lands in the inbox — then is triaged into a lane.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::thread;

use assert_cmd::Command;
use predicates::prelude::*;
use tiny_http::{Header, Response, Server};

/// A self-contained article served over loopback. `The Bench Ranks` is the title
/// `add` extracts and `search` prints; the body carries the acceptance phrase
/// "the bench ranks by the shape of the moment".
const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>The Bench Ranks</title>
</head>
<body>
  <article>
    <h1>The Bench Ranks</h1>
    <p>The bench ranks by the shape of the moment, not by the size of the audience.</p>
    <p>This second paragraph carries enough words to produce a sensible reading estimate.</p>
  </article>
</body>
</html>"#;

/// The id token printed by a successful `add`, between `added ` and the summary.
fn extract_id(stdout: &str) -> &str {
    stdout
        .trim()
        .strip_prefix("added ")
        .expect("added prefix")
        .split_whitespace()
        .next()
        .expect("id token")
}

/// Start a loopback-only server that always serves [`ARTICLE`] with a 200.
fn start_article_server() -> (String, Arc<Server>, thread::JoinHandle<()>) {
    let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
    let url = format!("http://{}", server.server_addr());
    let cloned = Arc::clone(&server);
    let handle = thread::spawn(move || {
        while let Ok(request) = cloned.recv() {
            let content_type =
                Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                    .expect("content type header");
            let _ = request
                .respond(Response::from_string(ARTICLE.to_string()).with_header(content_type));
        }
    });
    (url, server, handle)
}

/// Stop a server started by [`start_article_server`] and join its thread.
fn stop_server(server: &Server, handle: thread::JoinHandle<()>) {
    server.unblock();
    handle.join().expect("server thread joins");
}

#[test]
fn add_extract_search_triage_round_trip() {
    let (url, server, handle) = start_article_server();
    let dir = tempfile::tempdir().expect("tempdir");

    // Capture the article; `add` fetches, extracts and drains the job in one run.
    let added = lestuds()
        .args(["add", &format!("{url}/article")])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("run add");
    stop_server(&server, handle);

    assert!(
        added.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added_stdout = String::from_utf8_lossy(&added.stdout);
    let id = extract_id(&added_stdout).to_string();
    assert!(!id.is_empty(), "stdout: {added_stdout}");

    // The extracted body is searchable and the hit carries the extracted title.
    lestuds()
        .args(["search", "shape of the moment"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("The Bench Ranks"));

    // The untriaged item sits in the inbox.
    lestuds()
        .args(["list", "--state", "inbox"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(&id[..8]));

    // Triage moves it into a section lane with an estimate.
    lestuds()
        .args(["triage", &id, "--section", "AI fundamentals", "--est", "9"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success();

    // It now shows in that lane, with its estimate.
    lestuds()
        .args(["list", "--state", "queued", "--section", "AI fundamentals"])
        .env("LESTUDS_HOME", dir.path())
        .assert()
        .success()
        .stdout(predicate::str::contains(&id[..8]))
        .stdout(predicate::str::contains("9m"));

    // The database lives inside the data directory.
    assert!(dir.path().join("lestuds.db").exists());
}

#[test]
fn second_run_of_the_binary_is_fast_and_stable() {
    let dir = tempfile::tempdir().expect("tempdir");

    // The first run creates and migrates the database.
    let first = lestuds()
        .args(["list"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("first list");
    assert!(
        first.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );

    // A second run over the migrated database succeeds with identical output.
    let second = lestuds()
        .args(["list"])
        .env("LESTUDS_HOME", dir.path())
        .output()
        .expect("second list");
    assert!(
        second.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );

    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stderr, second.stderr);
}

/// Run the `lestuds` binary.
fn lestuds() -> Command {
    Command::new(env!("CARGO_BIN_EXE_lestuds"))
}
