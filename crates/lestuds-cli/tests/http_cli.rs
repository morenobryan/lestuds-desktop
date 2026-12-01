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
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use assert_cmd::Command;
use lestuds_api::{
    start, ApiConfig, ApiHandle, ApiMode, ExtractionGate, ExtractionWorker, WORKER_INTERVAL,
};
use lestuds_core::{Clock, ExtractionStatus, Item, ItemId, Medium, NewItem, SystemClock};
use lestuds_store::config::{Config, Token};
use lestuds_store::{Content, Store};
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
    command.env("LESTUDS_HOME", home);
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
            reconcile_all_runs: false,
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
