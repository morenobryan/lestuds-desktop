//! CLI-over-HTTP contract: transport selection, fallback and the remote summary.
//!
//! Every test runs the API from a home (`A`) that is different from the CLI's home
//! (`B`), and gives `B` a config/token that points at `A`. A local-only item in `B`
//! makes it visible when a command talks to the wrong database.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command as ProcessCommand, Stdio};
use std::str::FromStr;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use assert_cmd::Command;
use lestuds_api::{
    start, ApiConfig, ApiHandle, ApiMode, ExtractionGate, ExtractionWorker, WORKER_INTERVAL,
};
use lestuds_core::{
    Clock, ExtractionStatus, Item, ItemId, Medium, NewItem, SectionId, SectionKind, SystemClock,
    UuidGen,
};
use lestuds_store::config::{CommandSpec, Config, Token};
use lestuds_store::{Content, RunKind, Store};
use tiny_http::{Header, Response, Server};
use tokio::sync::{broadcast, Notify, RwLock};

/// A small article the API worker can fetch and extract.
const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Remote Article</title>
</head>
<body>
  <article>
    <h1>Remote Article</h1>
    <p>The remote worker extracts this sentence so the CLI can poll for it.</p>
  </article>
</body>
</html>"#;

/// Run the `lestuds` binary against a data home.
fn cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_lestuds"));
    command
        .env("LESTUDS_HOME", home)
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "")
        .env("no_proxy", "");
    command
}

/// The id token printed by a successful `add`.
fn extract_id(stdout: &str) -> &str {
    stdout
        .trim()
        .strip_prefix("added ")
        .expect("added prefix")
        .split_whitespace()
        .next()
        .expect("id token")
}

/// Open and migrate the database in `home`, creating it if needed.
fn open_store(home: &Path) -> Store {
    let mut store = Store::open(&home.join("lestuds.db")).expect("open store");
    store.migrate().expect("migrate store");
    store
}

/// Insert a project item with searchable content into `store`.
fn seed_item(store: &Store, title: &str, body: &str) -> ItemId {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: title.to_string(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        SystemClock.now(),
    )
    .expect("build item");
    store.insert_item(&item).expect("insert item");
    store
        .put_content(
            item.id,
            &Content {
                html: format!("<p>{body}</p>"),
                text: body.to_string(),
                word_count: u32::try_from(body.split_whitespace().count()).expect("word count"),
            },
        )
        .expect("store content");
    item.id
}

/// Write a token file with owner-only permissions, as the real CLI would.
fn write_token(home: &Path, token: &str) {
    let path = home.join("token");
    fs::write(&path, token).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("token mode");
    }
}

/// A CLI home whose config points at `port` and whose token matches `token`.
fn cli_home(port: u16, token: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("tempdir");
    let config = Config {
        port,
        ..Config::default()
    };
    config.save(home.path()).expect("save config");
    write_token(home.path(), token);
    home
}

/// A CLI home whose config points at `port` but whose token is a fresh valid value.
fn cli_home_with_wrong_token(port: u16) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("tempdir");
    let config = Config {
        port,
        ..Config::default()
    };
    config.save(home.path()).expect("save config");
    Token::load_or_create(home.path()).expect("create a different token");
    home
}

/// A loopback article server for extraction-through-the-worker tests.
struct ArticleServer {
    url: String,
    server: Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ArticleServer {
    fn start() -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("article server"));
        let url = format!("http://{}", server.server_addr());
        let cloned = Arc::clone(&server);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                let content_type =
                    Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                        .expect("content type");
                let _ = request.respond(Response::from_string(ARTICLE).with_header(content_type));
            }
        });
        Self {
            url,
            server,
            thread: Some(thread),
        }
    }
}

impl Drop for ArticleServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A loopback server that answers every request with one fixed status.
struct StatusServer {
    port: u16,
    server: Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl StatusServer {
    fn start(status: u16) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("status server"));
        let port = server.server_addr().to_ip().expect("IP listener").port();
        let cloned = Arc::clone(&server);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                let _ = request.respond(Response::empty(status));
            }
        });
        Self {
            port,
            server,
            thread: Some(thread),
        }
    }
}

impl Drop for StatusServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A server that answers health and capture quickly but delays item polling past
/// the CLI's 15 s deadline.
struct SlowItemServer {
    port: u16,
    server: Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl SlowItemServer {
    fn start() -> Self {
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some("http://127.0.0.1:1/slow".to_string()),
                title: "Slow item".to_string(),
                medium: Medium::Article,
                section_id: None,
                est_minutes: None,
            },
            SystemClock.now(),
        )
        .expect("build slow item");
        let item_json = serde_json::to_string(&item).expect("serialize slow item");

        let server = Arc::new(Server::http("127.0.0.1:0").expect("slow server"));
        let port = server.server_addr().to_ip().expect("IP listener").port();
        let cloned = Arc::clone(&server);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                let method = request.method().as_str().to_string();
                let url = request.url().to_string();
                if method == "GET" && url == "/api/v1/health" {
                    let _ = request.respond(
                        Response::from_string(r#"{"status":"ok","version":"test"}"#)
                            .with_status_code(200),
                    );
                } else if method == "POST" && url == "/api/v1/items" {
                    let content_type =
                        Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                            .expect("content type");
                    let _ = request.respond(
                        Response::from_string(item_json.clone())
                            .with_status_code(201)
                            .with_header(content_type),
                    );
                } else if method == "GET" && url.starts_with("/api/v1/items/") {
                    let body = item_json.clone();
                    // Respond late on a detached thread so the main recv loop keeps
                    // accepting; the CLI must time out before this answer arrives.
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(30));
                        let content_type =
                            Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                                .expect("content type");
                        let _ =
                            request.respond(Response::from_string(body).with_header(content_type));
                    });
                } else {
                    let _ = request.respond(Response::empty(404));
                }
            }
        });
        Self {
            port,
            server,
            thread: Some(thread),
        }
    }
}

impl Drop for SlowItemServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// An API started from home `A`, optionally with the extraction worker.
struct ApiServer {
    #[allow(dead_code)] // keeps the API home alive for the test
    home: tempfile::TempDir,
    store: Arc<Store>,
    handle: Option<ApiHandle>,
    worker: Option<ExtractionWorker>,
    token: String,
    port: u16,
}

impl ApiServer {
    fn start(with_worker: bool) -> Self {
        let home = tempfile::tempdir().expect("api tempdir");
        let mut store = Store::open(&home.path().join("lestuds.db")).expect("open store");
        store.migrate().expect("migrate store");
        let store = Arc::new(store);

        let config = Config::load(home.path()).expect("load config");
        let token = Token::load_or_create(home.path()).expect("load token");
        let exposed = token.expose().to_string();
        let (events, _receiver) = broadcast::channel(16);

        let handle = start(ApiConfig {
            home: home.path().to_path_buf(),
            store: Arc::clone(&store),
            port: 0,
            token: Arc::new(RwLock::new(token)),
            config: Arc::new(RwLock::new(config)),
            config_lock: Arc::new(tokio::sync::Mutex::new(())),
            events,
            extraction_gate: ExtractionGate::default(),
            extraction_trigger: Arc::new(Notify::new()),
            mode: ApiMode::Headless,
            pairing: None,
            command_timeout: lestuds_api::COMMAND_TIMEOUT,
            canonical_port: None,
        })
        .expect("start API");

        let port = handle.addr.port();
        let worker = with_worker.then(|| {
            ExtractionWorker::start(Arc::clone(&store), WORKER_INTERVAL, handle.worker_trigger())
                .expect("start worker")
        });

        Self {
            home,
            store,
            handle: Some(handle),
            worker,
            token: exposed,
            port,
        }
    }

    fn stop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.shutdown();
        }
        if let Some(handle) = self.handle.take() {
            handle.shutdown();
        }
    }

    /// Start the worker after a test has arranged pre-existing work.
    fn start_worker(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let handle = self.handle.as_ref().expect("API handle is running");
        self.worker = Some(
            ExtractionWorker::start(
                Arc::clone(&self.store),
                WORKER_INTERVAL,
                handle.worker_trigger(),
            )
            .expect("start worker"),
        );
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[test]
fn http_list_and_search_read_the_server_home_not_the_cli_home() {
    let api = ApiServer::start(false);
    seed_item(
        &api.store,
        "Remote article",
        "a shared needle lives only in the server home",
    );

    let cli_home = cli_home(api.port, &api.token);
    let local = open_store(cli_home.path());
    seed_item(
        &local,
        "Local article",
        "a shared needle lives only in the local home",
    );
    drop(local);

    let list = cli(cli_home.path()).arg("list").output().expect("run list");
    assert!(
        list.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let stdout = String::from_utf8_lossy(&list.stdout);
    assert!(stdout.contains("Remote article"), "stdout: {stdout}");
    assert!(!stdout.contains("Local article"), "stdout: {stdout}");

    let search = cli(cli_home.path())
        .args(["search", "needle"])
        .output()
        .expect("run search");
    assert!(
        search.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&search.stderr)
    );
    let stdout = String::from_utf8_lossy(&search.stdout);
    assert!(stdout.contains("Remote article"), "stdout: {stdout}");
    assert!(!stdout.contains("Local article"), "stdout: {stdout}");
    assert!(stdout.contains("[needle]"), "stdout: {stdout}");
}

#[test]
fn unreachable_api_falls_back_to_the_cli_database() {
    let mut api = ApiServer::start(false);
    let port = api.port;
    let token = api.token.clone();
    api.stop();

    let cli_home = cli_home(port, &token);
    let local = open_store(cli_home.path());
    seed_item(&local, "Local fallback", "the local database still answers");
    drop(local);

    let list = cli(cli_home.path()).arg("list").output().expect("run list");
    assert!(
        list.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let stdout = String::from_utf8_lossy(&list.stdout);
    assert!(stdout.contains("Local fallback"), "stdout: {stdout}");
}

#[test]
fn token_mismatch_exits_one_and_writes_no_local_database() {
    let api = ApiServer::start(false);
    let cli_home = cli_home_with_wrong_token(api.port);
    let url = "http://127.0.0.1:1/token-mismatch";

    let output = cli(cli_home.path())
        .args(["add", "--no-fetch", url])
        .output()
        .expect("run add");
    assert!(!output.status.success(), "a rejected token must fail");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("token mismatch"), "stderr: {stderr}");

    assert!(
        !cli_home.path().join("lestuds.db").exists(),
        "a token mismatch must not fall back to (or create) the local database"
    );
    assert_eq!(
        api.store
            .list_items(&lestuds_store::ItemFilter::default())
            .expect("list api items")
            .items
            .len(),
        0,
        "the rejected request must not capture on the server either"
    );
}

#[test]
fn triage_over_http_files_the_server_item() {
    let api = ApiServer::start(false);
    let cli_home = cli_home(api.port, &api.token);

    let added = cli(cli_home.path())
        .args(["add", "--no-fetch", "http://127.0.0.1:1/triage"])
        .output()
        .expect("run add");
    assert!(added.status.success());
    let stdout = String::from_utf8_lossy(&added.stdout);
    let id = extract_id(&stdout).to_string();

    let triaged = cli(cli_home.path())
        .args(["triage", &id, "--section", "AI", "--est", "7"])
        .output()
        .expect("run triage");
    assert!(
        triaged.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&triaged.stderr)
    );
    let stdout = String::from_utf8_lossy(&triaged.stdout);
    assert!(stdout.contains("AI"), "stdout: {stdout}");

    let listed = cli(cli_home.path())
        .args(["list", "--state", "queued", "--section", "AI"])
        .output()
        .expect("run list");
    assert!(
        listed.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let stdout = String::from_utf8_lossy(&listed.stdout);
    assert!(stdout.contains(&id[..8]), "stdout: {stdout}");
    assert!(stdout.contains("7m"), "stdout: {stdout}");
    assert!(
        !cli_home.path().join("lestuds.db").exists(),
        "HTTP triage/list must not create the CLI home's database"
    );
}

#[test]
fn non_200_health_is_a_server_error_not_a_fallback() {
    for status in [500_u16, 404] {
        let squatter = StatusServer::start(status);
        let cli_home = cli_home_with_wrong_token(squatter.port);

        let output = cli(cli_home.path())
            .args(["add", "--no-fetch", "http://127.0.0.1:1/squatter"])
            .output()
            .expect("run add");
        assert_eq!(
            output.status.code(),
            Some(1),
            "HTTP {status} health must fail, not fall back"
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&format!("returned HTTP {status}")),
            "stderr: {stderr}"
        );
        assert!(
            !cli_home.path().join("lestuds.db").exists(),
            "HTTP {status} health must not create the local database"
        );
    }
}

#[test]
fn empty_search_and_zero_limit_report_no_matches_over_http() {
    let api = ApiServer::start(false);
    seed_item(&api.store, "Searchable", "a needle in the body");
    let cli_home = cli_home(api.port, &api.token);

    for args in [
        vec!["search", ""],
        vec!["search", "   "],
        vec!["search", "needle", "--limit", "0"],
    ] {
        let output = cli(cli_home.path())
            .args(&args)
            .output()
            .expect("run search");
        assert!(
            output.status.success(),
            "args {args:?} stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("no matches"),
            "args {args:?} stdout: {stdout}"
        );
    }
}

#[test]
fn triage_prints_the_server_resolved_section_name() {
    let api = ApiServer::start(false);
    let cli_home = cli_home(api.port, &api.token);

    cli(cli_home.path())
        .args([
            "add",
            "--no-fetch",
            "--section",
            "AI",
            "http://127.0.0.1:1/lane-head",
        ])
        .assert()
        .success();
    let added = cli(cli_home.path())
        .args(["add", "--no-fetch", "http://127.0.0.1:1/lane-inbox"])
        .output()
        .expect("run add");
    assert!(added.status.success());
    let stdout = String::from_utf8_lossy(&added.stdout);
    let id = extract_id(&stdout).to_string();

    let triaged = cli(cli_home.path())
        .args(["triage", &id, "--section", "  ai  "])
        .output()
        .expect("run triage");
    assert!(
        triaged.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&triaged.stderr)
    );
    let stdout = String::from_utf8_lossy(&triaged.stdout);
    assert!(stdout.contains("-> AI"), "stdout: {stdout}");
    assert!(!stdout.contains("->   ai"), "stdout: {stdout}");
}

#[test]
fn add_over_http_polls_the_server_worker_and_prints_the_summary() {
    let article = ArticleServer::start();
    let api = ApiServer::start(true);
    let cli_home = cli_home(api.port, &api.token);
    let url = format!("{}/poller", article.url);

    let output = cli(cli_home.path())
        .args(["add", url.as_str()])
        .output()
        .expect("run add");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("added "), "stdout: {stdout}");
    assert!(stdout.trim_end().ends_with(" ok"), "stdout: {stdout}");

    let id = ItemId::from_str(extract_id(&stdout)).expect("printed id is a UUID");
    let stored = api
        .store
        .get_item(id)
        .expect("read server item")
        .expect("server item exists");
    assert_eq!(stored.extraction_status, ExtractionStatus::Ok);
    assert!(
        !cli_home.path().join("lestuds.db").exists(),
        "an HTTP add must not create the CLI home's database"
    );
}

#[test]
fn add_over_http_duplicate_prints_the_existing_id() {
    let api = ApiServer::start(false);
    let cli_home = cli_home(api.port, &api.token);
    let url = "http://127.0.0.1:1/duplicate";

    let first = cli(cli_home.path())
        .args(["add", "--no-fetch", url])
        .output()
        .expect("first add");
    assert!(first.status.success());
    let first_stdout = String::from_utf8_lossy(&first.stdout);
    let id = extract_id(&first_stdout).to_string();

    let second = cli(cli_home.path())
        .args(["add", "--no-fetch", url])
        .output()
        .expect("second add");
    assert!(
        second.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(stdout.contains("already saved:"), "stdout: {stdout}");
    assert!(stdout.contains(&id), "stdout: {stdout}");

    assert_eq!(
        api.store
            .list_items(&lestuds_store::ItemFilter::default())
            .expect("list api items")
            .items
            .len(),
        1
    );
}

#[test]
fn duplicate_over_http_with_fetch_rearms_a_dead_extraction() {
    let article = ArticleServer::start();
    let mut api = ApiServer::start(false);
    let cli_home = cli_home(api.port, &api.token);
    let url = format!("{}/rearm", article.url);

    let first = cli(cli_home.path())
        .args(["add", "--no-fetch", url.as_str()])
        .output()
        .expect("first add");
    assert!(first.status.success());
    let stdout = String::from_utf8_lossy(&first.stdout);
    let id = ItemId::from_str(extract_id(&stdout)).expect("printed id");

    let now = SystemClock.now();
    let job = api
        .store
        .claim_job(now)
        .expect("claim job")
        .expect("queued job");
    for attempt in 1..=3 {
        api.store
            .fail_job(job.id, "dead extraction", now, 3)
            .expect("fail job");
        let expected = if attempt < 3 {
            ExtractionStatus::Pending
        } else {
            ExtractionStatus::Failed
        };
        assert_eq!(
            api.store
                .get_item(id)
                .expect("read item")
                .expect("item")
                .extraction_status,
            expected
        );
    }

    api.start_worker();
    let second = cli(cli_home.path())
        .args(["add", url.as_str()])
        .output()
        .expect("second add");
    assert!(
        second.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(stdout.contains("already saved:"), "stdout: {stdout}");
    assert!(!stdout.contains("added "), "stdout: {stdout}");
    assert_eq!(
        api.store
            .get_item(id)
            .expect("read item")
            .expect("item")
            .extraction_status,
        ExtractionStatus::Ok,
        "a duplicate with fetch must re-arm and settle the extraction"
    );
}

#[test]
fn add_no_fetch_over_http_returns_without_polling() {
    let api = ApiServer::start(false);
    let cli_home = cli_home(api.port, &api.token);
    let started = Instant::now();

    let output = cli(cli_home.path())
        .args(["add", "--no-fetch", "http://127.0.0.1:1/immediate"])
        .output()
        .expect("run add");
    let elapsed = started.elapsed();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("added "), "stdout: {stdout}");
    assert!(stdout.contains("pending"), "stdout: {stdout}");
    assert!(
        elapsed < Duration::from_secs(5),
        "no-fetch must not poll the extraction worker (took {elapsed:?})"
    );

    // The API capture route always queues extraction. `--no-fetch` only skips
    // waiting; with no worker in this test the durable job stays pending for a
    // later run.
    let id = ItemId::from_str(extract_id(&stdout)).expect("printed id");
    assert_eq!(
        api.store
            .get_item(id)
            .expect("read item")
            .expect("item")
            .extraction_status,
        ExtractionStatus::Pending
    );
}

#[test]
fn slow_item_poll_is_bounded_by_the_fifteen_second_deadline() {
    let slow = SlowItemServer::start();
    let cli_home = cli_home_with_wrong_token(slow.port);
    let started = Instant::now();

    let output = cli(cli_home.path())
        .args(["add", "http://127.0.0.1:1/slow"])
        .output()
        .expect("run add");
    let elapsed = started.elapsed();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("added "), "stdout: {stdout}");
    assert!(stdout.contains("pending"), "stdout: {stdout}");
    assert!(
        elapsed >= Duration::from_secs(10),
        "the poll must actually wait toward the deadline (took {elapsed:?})"
    );
    assert!(
        elapsed < Duration::from_secs(19),
        "the per-request timeout must fit inside the 15 s deadline (took {elapsed:?})"
    );
}

// --- M4 CLI suggest/audit: real `lestuds serve` plus Python fixtures. ---

/// A suggestion command that records two proposals for its own run.
const SUGGEST_FIXTURE: &str = r#"
import json, os, sys, urllib.request

run = os.environ["LESTUDS_RUN_ID"]
base = os.environ["LESTUDS_API_URL"]
token = os.environ["LESTUDS_TOKEN"]
section = os.environ["LESTUDS_SECTION"]
if section.strip().lower() != "ai":
    print(f"unexpected section: {section}", file=sys.stderr)
    sys.exit(2)

items = [
    {
        "url": f"https://example.com/{run}/one",
        "title": f"Fixture one {run}",
        "medium": "article",
        "rationale": "The fixture proves the refresh command ran.",
    },
    {
        "url": f"https://example.com/{run}/two",
        "title": f"Fixture two {run}",
        "medium": "paper",
        "rationale": "A second proposal checks the counted batch.",
    },
]
body = json.dumps({"run_id": run, "items": items}).encode()
request = urllib.request.Request(
    base + "/api/v1/suggestions",
    data=body,
    headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    method="POST",
)
with urllib.request.urlopen(request) as response:
    assert response.status == 201, response.status
"#;

/// An audit command that records one verdict for the embedded item.
const AUDIT_FIXTURE: &str = r#"
import json, os, sys, urllib.request

run = os.environ["LESTUDS_RUN_ID"]
base = os.environ["LESTUDS_API_URL"]
token = os.environ["LESTUDS_TOKEN"]
item = "__ITEM_ID__"
body = json.dumps({
    "run_id": run,
    "verdicts": [
        {
            "item_id": item,
            "grade": "fresh",
            "reason": "The fixture judged the item fresh.",
            "proposed_action": "none",
        }
    ],
}).encode()
request = urllib.request.Request(
    base + "/api/v1/audits",
    data=body,
    headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    method="POST",
)
with urllib.request.urlopen(request) as response:
    assert response.status == 201, response.status
"#;

/// A command that fails and writes a recognisable log line.
const FAILING_FIXTURE: &str = r#"
import sys

print("fixture exploded while refreshing", file=sys.stderr)
sys.exit(3)
"#;

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    listener.local_addr().expect("addr").port()
}

fn health_check(port: u16) -> bool {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_millis(250)))
        .build()
        .into();
    agent
        .get(format!("http://127.0.0.1:{port}/api/v1/health"))
        .call()
        .is_ok_and(|response| response.status() == 200)
}

/// A child `lestuds serve` that kills itself when the test ends.
struct ServeProcess {
    child: Child,
}

impl ServeProcess {
    fn start(home: &Path, port: u16) -> Self {
        let child = ProcessCommand::new(env!("CARGO_BIN_EXE_lestuds"))
            .args(["serve", "--port", &port.to_string()])
            .env("LESTUDS_HOME", home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn serve");
        let mut serve = Self { child };
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if health_check(port) {
                return serve;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = serve.child.kill();
        let _ = serve.child.wait();
        panic!("serve did not answer /health");
    }
}

impl Drop for ServeProcess {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let pid = self.child.id().to_string();
            let _ = ProcessCommand::new("kill").args(["-INT", &pid]).status();
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if self.child.try_wait().ok().flatten().is_some() {
                    return;
                }
                thread::sleep(Duration::from_millis(25));
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Create a home with an `AI` section, a fixed port and a token.
fn freshness_home(port: u16) -> (tempfile::TempDir, SectionId) {
    let home = tempfile::tempdir().expect("tempdir");
    let store = open_store(home.path());
    let section = store
        .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
        .expect("insert section");
    drop(store);

    let mut config = Config::load(home.path()).expect("load config");
    config.port = port;
    config.save(home.path()).expect("save config");
    Token::load_or_create(home.path()).expect("create token");
    (home, section.id)
}

/// Add or replace one section command in the home's config.
fn configure_command(home: &Path, section: SectionId, kind: RunKind, argv: Vec<String>) {
    let mut config = Config::load(home).expect("load config");
    let spec = config
        .section_commands
        .entry(section.to_string())
        .or_insert_with(|| CommandSpec {
            refresh: Vec::new(),
            audit: Vec::new(),
        });
    match kind {
        RunKind::Refresh => spec.refresh = argv,
        RunKind::Audit => spec.audit = argv,
    }
    config.save(home).expect("save config");
}

/// Write a fixture script into the serve home and return its path.
fn write_fixture(home: &Path, name: &str, contents: &str) -> String {
    let path = home.join(name);
    fs::write(&path, contents).expect("write fixture");
    path.to_string_lossy().into_owned()
}

/// Insert a queued item into `section` and return its id.
fn seed_section_item(home: &Path, section: SectionId) -> ItemId {
    let store = open_store(home);
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.com/audit-target".to_string()),
            title: "Audit target".to_string(),
            medium: Medium::Article,
            section_id: Some(section),
            est_minutes: None,
        },
        SystemClock.now(),
    )
    .expect("build item");
    store.insert_item(&item).expect("insert item");
    item.id
}

/// The real interpreter behind any Python shim.
///
/// Section commands run with a cleared environment, so a bare `python3` that is
/// an asdf/pyenv shim fails; the absolute interpreter path is portable.
fn python_executable() -> String {
    let output = ProcessCommand::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .expect("run python3");
    assert!(output.status.success(), "python3 must be installed");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn python_argv(script: String) -> Vec<String> {
    vec![python_executable(), script]
}

#[test]
fn suggest_resolves_section_polls_and_prints_the_proposal_count() {
    let port = free_port();
    let (home, section) = freshness_home(port);
    let script = write_fixture(home.path(), "suggest.py", SUGGEST_FIXTURE);
    configure_command(home.path(), section, RunKind::Refresh, python_argv(script));
    let _serve = ServeProcess::start(home.path(), port);

    let output = cli(home.path())
        .args(["suggest", "  ai  "])
        .output()
        .expect("run suggest");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("run "), "stdout: {stdout}");
    assert!(
        stdout.contains("finished (2 proposals)"),
        "stdout: {stdout}"
    );

    let store = open_store(home.path());
    let suggestions = store
        .list_suggestions(None, None)
        .expect("list suggestions");
    assert_eq!(suggestions.len(), 2, "the fixture posted two proposals");
}

#[test]
fn audit_resolves_section_polls_and_prints_the_verdict_count() {
    let port = free_port();
    let (home, section) = freshness_home(port);
    let item = seed_section_item(home.path(), section);
    let script = write_fixture(
        home.path(),
        "audit.py",
        &AUDIT_FIXTURE.replace("__ITEM_ID__", &item.to_string()),
    );
    configure_command(home.path(), section, RunKind::Audit, python_argv(script));
    let _serve = ServeProcess::start(home.path(), port);

    let output = cli(home.path())
        .args(["audit", "AI"])
        .output()
        .expect("run audit");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("finished (1 proposals)"),
        "stdout: {stdout}"
    );

    let store = open_store(home.path());
    assert_eq!(
        store
            .list_verdicts(None, None)
            .expect("list verdicts")
            .len(),
        1
    );
}

#[test]
fn suggest_without_a_command_reports_the_api_conflict_and_exits_one() {
    let port = free_port();
    let (home, _section) = freshness_home(port);
    let _serve = ServeProcess::start(home.path(), port);

    let output = cli(home.path())
        .args(["suggest", "AI"])
        .output()
        .expect("run suggest");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no command is configured for this section"),
        "stderr: {stderr}"
    );
}

#[test]
fn suggest_with_an_unknown_section_lists_the_available_names() {
    let port = free_port();
    let (home, _section) = freshness_home(port);
    let _serve = ServeProcess::start(home.path(), port);

    let output = cli(home.path())
        .args(["suggest", "Missing"])
        .output()
        .expect("run suggest");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unknown section"), "stderr: {stderr}");
    assert!(stderr.contains("AI"), "stderr: {stderr}");
}

#[test]
fn suggest_requires_the_api_and_never_falls_back_to_direct_execution() {
    let port = free_port();
    let (home, section) = freshness_home(port);
    let marker = home.path().join("ran-directly");
    let script = write_fixture(
        home.path(),
        "marker.py",
        &format!(
            "from pathlib import Path\nPath({:?}).write_text('ran')\n",
            marker.to_string_lossy()
        ),
    );
    configure_command(home.path(), section, RunKind::Refresh, python_argv(script));

    let output = cli(home.path())
        .args(["suggest", "AI"])
        .output()
        .expect("run suggest");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("start lestuds or lestuds serve"),
        "stderr: {stderr}"
    );
    assert!(
        !marker.exists(),
        "the CLI must not run a section command without the API"
    );
}

#[test]
fn suggest_with_a_mismatched_token_exits_one() {
    let port = free_port();
    let (serve_home, _section) = freshness_home(port);
    let _serve = ServeProcess::start(serve_home.path(), port);

    let cli_home = cli_home_with_wrong_token(port);
    let output = cli(cli_home.path())
        .args(["suggest", "AI"])
        .output()
        .expect("run suggest");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("token mismatch"), "stderr: {stderr}");
}

#[test]
fn a_failed_run_prints_its_log_tail_and_exits_one() {
    let port = free_port();
    let (home, section) = freshness_home(port);
    let script = write_fixture(home.path(), "fail.py", FAILING_FIXTURE);
    configure_command(home.path(), section, RunKind::Refresh, python_argv(script));
    let _serve = ServeProcess::start(home.path(), port);

    let output = cli(home.path())
        .args(["suggest", "AI"])
        .output()
        .expect("run suggest");
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("failed (0 proposals)"), "stdout: {stdout}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("fixture exploded while refreshing"),
        "stderr: {stderr}"
    );
}
