//! Milestone acceptance: the M3 capture contract through every real surface.
//!
//! These tests drive the three clients that share the loopback API — the Chrome
//! extension (through the exact request shapes `extension/api.js` sends), the CLI
//! over HTTP, and the real `lestuds serve` binary — against a temporary home and a
//! loopback fixture page. They prove pairing approval and idempotent token
//! delivery, extension capture and CORS, worker extraction, CLI list/search/triage,
//! content reads, duplicate handling, token rotation, and the direct-SQLite
//! fallback after the server stops.
//!
//! Pairing approval is simulated through the same [`PairingManager`] the desktop
//! app calls; the native modal itself is not exercised here (see the Task 9
//! report/README). The extension half of these tests is a server-side copy of the
//! `extension/api.js` and `capture.js` request shapes, not execution of those JS
//! modules; the extension's own Node units cover the real module.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::{
    fs,
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    str::FromStr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use assert_cmd::Command as AssertCommand;
use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode, ExtractionGate, PairingManager};
use lestuds_core::{Clock, ExtractionStatus, Item, ItemId, Medium, NewItem, SystemClock};
use lestuds_store::{
    config::{Config, Token},
    Content, ItemFilter, Store,
};
use serde_json::{json, Value};
use time::OffsetDateTime;
use tokio::sync::{broadcast, Notify, RwLock};

/// A valid Chrome extension origin: `chrome-extension://` plus 32 `a`–`p` chars.
const EXTENSION: &str = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A normal web origin; it must never read or mutate the API.
const WEB_ORIGIN: &str = "https://evil.example";

/// The fixture article served to the headless worker.
const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Served Article</title>
  <meta name="author" content="Grace Hopper">
</head>
<body>
  <article>
    <h1>Served Article</h1>
    <p>The served fixture carries a distinctive needle for the CLI search.</p>
  </article>
</body>
</html>"#;

type BodyResponse = ureq::http::Response<ureq::Body>;

/// A forgiving HTTP agent: non-2xx responses are values, not transport errors.
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into()
}

fn read_json(mut response: BodyResponse) -> Value {
    let body = response.body_mut().read_to_string().expect("response body");
    serde_json::from_str(&body).expect("json body")
}

fn header(response: &BodyResponse, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

fn error_code(value: &Value) -> &str {
    value
        .pointer("/error/code")
        .and_then(Value::as_str)
        .expect("error code")
}

/// Assert the full CORS grant a paired extension receives.
fn assert_cors(response: &BodyResponse, origin: &str) {
    assert_eq!(
        header(response, "access-control-allow-origin").as_deref(),
        Some(origin)
    );
    assert_eq!(
        header(response, "access-control-allow-methods").as_deref(),
        Some("GET,POST,PATCH,OPTIONS")
    );
    assert_eq!(
        header(response, "access-control-allow-headers").as_deref(),
        Some("Authorization,Content-Type")
    );
    assert_eq!(header(response, "vary").as_deref(), Some("Origin"));
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

/// An in-process API in Desktop mode, where the app's approval prompt lives.
///
/// `handle` is declared before `home` so the server (and its store) shuts down
/// before the temporary data directory is removed.
struct DesktopFixture {
    handle: ApiHandle,
    store: Arc<Store>,
    home: tempfile::TempDir,
    token: String,
}

impl DesktopFixture {
    fn base(&self) -> String {
        format!("http://{}", self.handle.addr)
    }

    const fn pairing(&self) -> &PairingManager {
        self.handle
            .pairing
            .as_ref()
            .expect("desktop pairing manager")
    }
}

fn start_desktop_fixture(paired_origins: Vec<String>) -> DesktopFixture {
    let home = tempfile::tempdir().expect("tempdir");
    let mut config = Config::load(home.path()).expect("config");
    config.paired_origins = paired_origins;
    config.save(home.path()).expect("save config");
    let token = Token::load_or_create(home.path()).expect("token");
    let exposed = token.expose().to_owned();

    let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let store = Arc::new(store);
    let (events, _receiver) = broadcast::channel(16);
    let config = Arc::new(RwLock::new(config));
    let token = Arc::new(RwLock::new(token));
    let config_lock = Arc::new(tokio::sync::Mutex::new(()));

    let pairing = PairingManager::new(
        home.path().to_path_buf(),
        Arc::clone(&config),
        Arc::clone(&token),
        "http://127.0.0.1:0",
        Arc::clone(&config_lock),
    );

    let handle = start(ApiConfig {
        home: home.path().to_path_buf(),
        store: Arc::clone(&store),
        port: 0,
        token,
        config,
        config_lock,
        events,
        extraction_gate: ExtractionGate::default(),
        extraction_trigger: Arc::new(Notify::new()),
        mode: ApiMode::Desktop,
        pairing: Some(pairing),
        command_timeout: lestuds_api::COMMAND_TIMEOUT,
        reconcile_all_runs: true,
    })
    .expect("start desktop API");

    DesktopFixture {
        handle,
        store,
        home,
        token: exposed,
    }
}

fn create_pair(base: &str, origin: &str) -> Value {
    let response = agent()
        .post(format!("{base}/api/v1/pair/requests"))
        .header("Origin", origin)
        .header("Content-Type", "application/json")
        .send(json!({ "client_name": "lestuds for Chrome" }).to_string())
        .expect("pair request");
    assert_eq!(response.status().as_u16(), 200, "create pair request");
    assert_cors(&response, origin);
    read_json(response)
}

fn poll_pair(base: &str, origin: &str, id: &str) -> BodyResponse {
    agent()
        .get(format!("{base}/api/v1/pair/requests/{id}"))
        .header("Origin", origin)
        .call()
        .expect("pair poll")
}

#[test]
#[allow(clippy::too_many_lines)]
fn desktop_pairing_approval_delivers_the_same_token_and_capture_reaches_the_inbox() {
    let fixture = start_desktop_fixture(Vec::new());
    let base = fixture.base();

    // The extension popup asks to connect; the app sees exactly one prompt.
    let created = create_pair(&base, EXTENSION);
    assert_eq!(created["status"], "pending");
    let request_id = created["id"].as_str().expect("request id").to_owned();
    let prompts = fixture.pairing().pending();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].id, request_id);
    assert_eq!(prompts[0].origin, EXTENSION);
    assert_eq!(prompts[0].client_name, "lestuds for Chrome");

    // The app's Allow action is this manager call.
    block_on(
        fixture
            .pairing()
            .approve(&request_id, OffsetDateTime::now_utc()),
    )
    .expect("approve pairing");

    // Approved polling is idempotent: both polls carry the same token and api_url.
    let first = poll_pair(&base, EXTENSION, &request_id);
    assert_eq!(first.status().as_u16(), 200);
    assert_cors(&first, EXTENSION);
    let first_body = read_json(first);
    assert_eq!(first_body["status"], "approved");
    assert_eq!(first_body["token"], fixture.token);
    assert_eq!(first_body["api_url"], base);

    let second = poll_pair(&base, EXTENSION, &request_id);
    assert_eq!(second.status().as_u16(), 200);
    let second_body = read_json(second);
    assert_eq!(
        second_body, first_body,
        "approved polls must not rotate values"
    );

    let token = first_body["token"].as_str().expect("delivered token");

    // A capture from the extension Origin with the paired token and metadata.
    let capture = agent()
        .post(format!("{base}/api/v1/items"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(
            json!({
                "url": "https://example.com/m3-video",
                "title": "A Video About Capture",
                "byline": "Ada Lovelace",
                "site": "Example Journal",
                "medium": "video",
                "total_minutes": 13
            })
            .to_string(),
        )
        .expect("extension capture");
    assert_eq!(capture.status().as_u16(), 201, "capture status");
    assert_cors(&capture, EXTENSION);
    let item = read_json(capture);
    let item_id = item["id"].as_str().expect("item id").to_owned();
    assert_eq!(item["title"], "A Video About Capture");
    assert_eq!(item["byline"], "Ada Lovelace");
    assert_eq!(item["site"], "Example Journal");
    assert_eq!(item["medium"], "video");
    assert_eq!(item["total_minutes"], 13);
    assert_eq!(item["state"], "inbox");
    assert_eq!(
        item["extraction_status"], "pending",
        "the capture response must return before extraction settles"
    );

    // The inbox read the extension/app sees carries the same row and CORS grant.
    let inbox = agent()
        .get(format!("{base}/api/v1/items?state=inbox"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(token))
        .call()
        .expect("inbox");
    assert_eq!(inbox.status().as_u16(), 200);
    assert_cors(&inbox, EXTENSION);
    let page = read_json(inbox);
    let ids: Vec<&str> = page["items"]
        .as_array()
        .expect("items array")
        .iter()
        .filter_map(|entry| entry["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        vec![item_id.as_str()],
        "the capture must be in the inbox"
    );

    // Sections are readable with the extension Origin and token.
    let sections = agent()
        .get(format!("{base}/api/v1/sections"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(token))
        .call()
        .expect("sections");
    assert_eq!(sections.status().as_u16(), 200);
    assert_cors(&sections, EXTENSION);
    assert_eq!(read_json(sections), json!([]));

    // A normal web page is rejected before auth and receives no CORS grant.
    let web = agent()
        .get(format!("{base}/api/v1/items"))
        .header("Origin", WEB_ORIGIN)
        .header("Authorization", bearer(token))
        .call()
        .expect("web origin");
    assert_eq!(web.status().as_u16(), 403);
    assert!(
        header(&web, "access-control-allow-origin").is_none(),
        "a web origin must never get a CORS grant"
    );
    assert_eq!(error_code(&read_json(web)), "origin_not_allowed");

    // A web origin cannot mutate through POST, even with a valid token.
    let web_capture = agent()
        .post(format!("{base}/api/v1/items"))
        .header("Origin", WEB_ORIGIN)
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(json!({ "url": "https://evil.example/owned" }).to_string())
        .expect("web origin capture");
    assert_eq!(web_capture.status().as_u16(), 403);
    assert!(
        header(&web_capture, "access-control-allow-origin").is_none(),
        "a web origin must not mutate through a CORS grant"
    );
    assert_eq!(error_code(&read_json(web_capture)), "origin_not_allowed");

    // Nor can it use the pair route.
    let web_pair = agent()
        .post(format!("{base}/api/v1/pair/requests"))
        .header("Origin", WEB_ORIGIN)
        .header("Content-Type", "application/json")
        .send(json!({ "client_name": "not an extension" }).to_string())
        .expect("web origin pair");
    assert_eq!(web_pair.status().as_u16(), 403);
    assert!(
        header(&web_pair, "access-control-allow-origin").is_none(),
        "a web origin must never get a pair CORS grant"
    );
    assert_eq!(error_code(&read_json(web_pair)), "origin_not_allowed");

    // A paired-origin preflight advertises the authorization headers api.js sends.
    let items_preflight = agent()
        .options(format!("{base}/api/v1/items"))
        .header("Origin", EXTENSION)
        .header("Access-Control-Request-Method", "POST")
        .header(
            "Access-Control-Request-Headers",
            "authorization,content-type",
        )
        .call()
        .expect("items preflight");
    assert_eq!(items_preflight.status().as_u16(), 204);
    assert_cors(&items_preflight, EXTENSION);

    // The pair path preflight works for an unpaired extension origin.
    let preflight = agent()
        .options(format!("{base}/api/v1/pair/requests"))
        .header("Origin", EXTENSION)
        .header("Access-Control-Request-Method", "POST")
        .header("Access-Control-Request-Headers", "content-type")
        .call()
        .expect("pair preflight");
    assert_eq!(preflight.status().as_u16(), 204);
    assert_cors(&preflight, EXTENSION);

    // Rotation is the app's live path: the old token stops verifying at once.
    let rotated = block_on(fixture.handle.rotate_token()).expect("rotate token");
    let new_token = rotated.expose().to_owned();
    assert_ne!(new_token, token, "rotation must mint a new token");

    let old = agent()
        .get(format!("{base}/api/v1/items"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(token))
        .call()
        .expect("old token");
    assert_eq!(old.status().as_u16(), 403, "the old token must be rejected");
    assert_cors(&old, EXTENSION);
    assert_eq!(error_code(&read_json(old)), "invalid_token");

    let fresh = agent()
        .get(format!("{base}/api/v1/items"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&new_token))
        .call()
        .expect("new token");
    assert_eq!(fresh.status().as_u16(), 200, "the new token must work");
    assert_cors(&fresh, EXTENSION);

    let stored = Token::load_or_create(fixture.home.path()).expect("stored token");
    assert_eq!(stored.expose(), new_token, "disk and live token agree");
    let stored_config = Config::load(fixture.home.path()).expect("stored config");
    assert!(
        stored_config
            .paired_origins
            .iter()
            .any(|origin| origin == EXTENSION),
        "approval persists the paired origin across rotation"
    );
}

#[test]
fn extension_api_server_contract_copy_sections_and_save_receive_cors() {
    // This is a server-side copy of `extension/api.js` / `capture.js`: the same
    // headers and payloads, with no JavaScript execution. The real module is
    // covered by the extension's Node units; here we pin what the server must
    // accept and return, including the section dropdown shape and section_id save.
    let fixture = start_desktop_fixture(vec![EXTENSION.to_owned()]);
    let base = fixture.base();

    // Create the section an app/CLI client would have made before the popup loads.
    let created_section = agent()
        .post(format!("{base}/api/v1/sections"))
        .header("Accept", "application/json")
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .header("Content-Type", "application/json")
        .send(json!({ "name": "Extension Lane" }).to_string())
        .expect("create section");
    assert_eq!(created_section.status().as_u16(), 201);
    assert_cors(&created_section, EXTENSION);
    let section = read_json(created_section);
    let section_id = section["id"].as_str().expect("section id").to_owned();
    assert_eq!(section["name"], "Extension Lane");

    // api.js `sections()` sends Accept plus the bearer token; the browser attaches Origin.
    let sections = agent()
        .get(format!("{base}/api/v1/sections"))
        .header("Accept", "application/json")
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .call()
        .expect("sections as api.js");
    assert_eq!(sections.status().as_u16(), 200);
    assert_cors(&sections, EXTENSION);
    let sections = read_json(sections);
    let sections = sections.as_array().expect("sections array");
    assert_eq!(sections.len(), 1, "the popup needs the real section shape");
    assert_eq!(sections[0]["id"], section_id);
    assert_eq!(sections[0]["name"], "Extension Lane");

    // api.js `save()` sends the content-script metadata shape as JSON.
    let payload = json!({
        "url": "https://example.com/extension-contract",
        "title": "Extension Contract",
        "byline": "Grace Hopper",
        "site": "Example Journal",
        "medium": "video",
        "total_minutes": 7
    });
    let saved = agent()
        .post(format!("{base}/api/v1/items"))
        .header("Accept", "application/json")
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .header("Content-Type", "application/json")
        .send(payload.to_string())
        .expect("save as api.js");
    assert_eq!(saved.status().as_u16(), 201);
    assert_cors(&saved, EXTENSION);
    let item = read_json(saved);
    let item_id = item["id"].as_str().expect("item id").to_owned();
    assert_eq!(item["byline"], "Grace Hopper");
    assert_eq!(item["total_minutes"], 7);
    assert_eq!(item["state"], "inbox");

    // The same save maps to api.js's `{kind:"duplicate", existingItemId}` branch.
    let duplicate = agent()
        .post(format!("{base}/api/v1/items"))
        .header("Accept", "application/json")
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .header("Content-Type", "application/json")
        .send(payload.to_string())
        .expect("duplicate save");
    assert_eq!(duplicate.status().as_u16(), 409);
    assert_cors(&duplicate, EXTENSION);
    let error = read_json(duplicate);
    assert_eq!(error_code(&error), "duplicate");
    assert_eq!(
        error
            .pointer("/error/details/existing_item_id")
            .and_then(Value::as_str),
        Some(item_id.as_str())
    );

    // `buildCapturePayload(..., {sectionId})` sends section_id; the item is filed.
    let section_payload = json!({
        "url": "https://example.com/extension-section",
        "title": "Extension Section Contract",
        "section_id": section_id
    });
    let filed = agent()
        .post(format!("{base}/api/v1/items"))
        .header("Accept", "application/json")
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .header("Content-Type", "application/json")
        .send(section_payload.to_string())
        .expect("section save as api.js");
    assert_eq!(filed.status().as_u16(), 201);
    assert_cors(&filed, EXTENSION);
    let filed = read_json(filed);
    assert_eq!(filed["section_id"], section_id);
    assert_eq!(filed["state"], "queued");
    assert_eq!(filed["title"], "Extension Section Contract");
}

#[test]
fn forced_duplicate_keeps_one_row_and_rearms_a_dead_extraction() {
    let fixture = start_desktop_fixture(vec![EXTENSION.to_owned()]);
    let base = fixture.base();
    let url = "https://example.com/dead-extraction";

    let created = agent()
        .post(format!("{base}/api/v1/items"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .header("Content-Type", "application/json")
        .send(json!({ "url": url }).to_string())
        .expect("capture for dead extraction");
    assert_eq!(created.status().as_u16(), 201);
    let created = read_json(created);
    let id = ItemId::from_str(created["id"].as_str().expect("item id")).expect("uuid");

    let now = SystemClock.now();
    let job = fixture
        .store
        .claim_job(now)
        .expect("claim first job")
        .expect("capture queued a job");
    for attempt in 1..=3 {
        fixture
            .store
            .fail_job(job.id, "dead extraction", now, 3)
            .expect("fail job");
        let expected = if attempt < 3 {
            ExtractionStatus::Pending
        } else {
            ExtractionStatus::Failed
        };
        assert_eq!(
            fixture
                .store
                .get_item(id)
                .expect("read item")
                .expect("item exists")
                .extraction_status,
            expected
        );
    }
    assert_eq!(
        fixture
            .store
            .list_items(&ItemFilter::default())
            .expect("list items")
            .items
            .len(),
        1,
        "the capture created exactly one row"
    );

    let forced = agent()
        .post(format!("{base}/api/v1/items?force=true"))
        .header("Origin", EXTENSION)
        .header("Authorization", bearer(&fixture.token))
        .header("Content-Type", "application/json")
        .send(json!({ "url": url }).to_string())
        .expect("forced duplicate");
    assert_eq!(forced.status().as_u16(), 200);
    let forced = read_json(forced);
    assert_eq!(forced["id"], id.to_string());
    assert_eq!(
        forced["extraction_status"], "pending",
        "force re-arms the failed extraction"
    );

    let (status, _) = fixture
        .store
        .extraction_state(id)
        .expect("extraction state");
    assert_eq!(status, ExtractionStatus::Pending);
    let rearmed = fixture
        .store
        .claim_job(SystemClock.now())
        .expect("claim re-armed job")
        .expect("the re-armed job must be claimable");
    assert_eq!(rearmed.item_id, Some(id));
    assert_eq!(rearmed.attempts, 0, "the job is fresh, not the dead row");

    assert_eq!(
        fixture
            .store
            .list_items(&ItemFilter::default())
            .expect("list items after force")
            .items
            .len(),
        1,
        "force must not insert a second row"
    );
}

/// A loopback fixture site for the headless worker's network fetch.
struct ArticleServer {
    url: String,
    server: Arc<tiny_http::Server>,
    thread: Option<thread::JoinHandle<()>>,
    release: Arc<AtomicBool>,
}

impl ArticleServer {
    fn start() -> Self {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").expect("article server"));
        let url = format!("http://{}", server.server_addr());
        let release = Arc::new(AtomicBool::new(false));
        let cloned = Arc::clone(&server);
        let gate = Arc::clone(&release);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                // Hold the worker's fetch until the test has seen the immediate
                // capture response. This makes "initially pending" deterministic.
                while !gate.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(5));
                }
                let content_type = tiny_http::Header::from_bytes(
                    &b"Content-Type"[..],
                    &b"text/html; charset=utf-8"[..],
                )
                .expect("content type");
                let _ = request
                    .respond(tiny_http::Response::from_string(ARTICLE).with_header(content_type));
            }
        });
        Self {
            url,
            server,
            thread: Some(thread),
            release,
        }
    }

    fn release(&self) {
        self.release.store(true, Ordering::SeqCst);
    }
}

impl Drop for ArticleServer {
    fn drop(&mut self) {
        self.release();
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    listener.local_addr().expect("addr").port()
}

fn health(port: u16) -> bool {
    agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/health"))
        .call()
        .is_ok_and(|response| response.status() == 200)
}

fn wait_for_health(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if health(port) {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }
    health(port)
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("try_wait") {
            return Some(status);
        }
        thread::sleep(Duration::from_millis(25));
    }
    None
}

/// A spawned `lestuds serve` with a panic-safe guard and captured stderr.
///
/// The guard kills and reaps the child on any unwind, including a failed health
/// wait, so a test panic cannot leave a server holding the loopback port. Stderr
/// goes to a temporary file so startup and bind errors can be reported in the
/// assertion that failed.
struct ServeProcess {
    child: Option<Child>,
    stderr: tempfile::NamedTempFile,
    port: u16,
}

impl ServeProcess {
    fn spawn(home: &Path, port: u16) -> Self {
        let stderr = tempfile::NamedTempFile::new().expect("serve stderr file");
        let stderr_handle = stderr.reopen().expect("reopen serve stderr");
        let child = Command::new(env!("CARGO_BIN_EXE_lestuds"))
            .args(["serve", "--port", &port.to_string()])
            .env("LESTUDS_HOME", home)
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr_handle))
            .spawn()
            .expect("spawn serve");
        Self {
            child: Some(child),
            stderr,
            port,
        }
    }

    fn stderr_text(&self) -> String {
        fs::read_to_string(self.stderr.path()).unwrap_or_default()
    }

    fn wait_for_health(&self, timeout: Duration) -> bool {
        wait_for_health(self.port, timeout)
    }

    #[cfg(unix)]
    fn stop(&mut self, signal: &str) {
        let waited = {
            let child = self.child.as_mut().expect("serve is running");
            let pid = child.id().to_string();
            Command::new("kill")
                .args([signal, &pid])
                .status()
                .expect("send signal");
            wait_for_exit(child, Duration::from_secs(10))
        };
        let Some(status) = waited else {
            if let Some(child) = self.child.as_mut() {
                let _ = child.kill();
                let _ = child.wait();
            }
            panic!(
                "serve did not exit after {signal}; stderr: {}",
                self.stderr_text()
            );
        };
        let _ = self.child.take();
        assert!(
            status.success(),
            "serve must exit cleanly after {signal}; stderr: {}",
            self.stderr_text()
        );
    }

    #[cfg(not(unix))]
    fn stop(&mut self, _signal: &str) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ServeProcess {
    #[allow(clippy::print_stderr)]
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
            if std::thread::panicking() {
                let stderr = self.stderr_text();
                if !stderr.trim().is_empty() {
                    eprintln!("lestuds serve stderr:\n{stderr}");
                }
            }
        }
    }
}

fn cli(home: &Path) -> AssertCommand {
    let mut command = AssertCommand::new(env!("CARGO_BIN_EXE_lestuds"));
    command.env("LESTUDS_HOME", home);
    command
}

fn prepare_home(port: u16) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("tempdir");
    Config {
        port,
        ..Config::default()
    }
    .save(home.path())
    .expect("save config");
    Token::load_or_create(home.path()).expect("token");
    home
}

fn read_token(home: &Path) -> String {
    fs::read_to_string(home.join("token"))
        .expect("token file")
        .trim()
        .to_owned()
}

fn write_token(home: &Path, token: &str) {
    let path = home.join("token");
    fs::write(&path, token).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("token mode");
    }
}

/// A separate CLI home whose config/token point at the running server.
fn prepare_cli_home(port: u16, token: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("cli tempdir");
    Config {
        port,
        ..Config::default()
    }
    .save(home.path())
    .expect("save cli config");
    write_token(home.path(), token);
    home
}

/// Seed a local-only row in the CLI home so a direct read would be visible.
fn seed_decoy(home: &Path) {
    let mut store = Store::open(&home.join("lestuds.db")).expect("open decoy store");
    store.migrate().expect("migrate decoy store");
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "Decoy Local".to_owned(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        SystemClock.now(),
    )
    .expect("build decoy item");
    store.insert_item(&item).expect("insert decoy");
    store
        .put_content(
            item.id,
            &Content {
                html: "<p>distinctive decoy local</p>".to_owned(),
                text: "distinctive decoy local".to_owned(),
                word_count: 3,
            },
        )
        .expect("store decoy content");
}

fn capture(port: u16, token: &str, url: &str) -> BodyResponse {
    agent()
        .post(format!("http://127.0.0.1:{port}/api/v1/items"))
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(json!({ "url": url, "title": "Served capture" }).to_string())
        .expect("capture request")
}

fn item(port: u16, token: &str, id: &str) -> Value {
    let response = agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/items/{id}"))
        .header("Authorization", bearer(token))
        .call()
        .expect("item request");
    assert_eq!(response.status().as_u16(), 200);
    read_json(response)
}

fn wait_for_extraction(port: u16, token: &str, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut latest = item(port, token, id);
    while Instant::now() < deadline {
        if latest["extraction_status"] == "ok" {
            return latest;
        }
        thread::sleep(Duration::from_millis(50));
        latest = item(port, token, id);
    }
    latest
}

#[test]
#[allow(clippy::too_many_lines)]
fn serve_and_cli_prove_capture_extraction_duplicate_rotation_and_fallback() {
    let article = ArticleServer::start();
    let port = free_port();
    let home = prepare_home(port);
    let mut serve = ServeProcess::spawn(home.path(), port);
    assert!(
        serve.wait_for_health(Duration::from_secs(10)),
        "serve must answer /health; stderr: {}",
        serve.stderr_text()
    );

    let token = read_token(home.path());
    let cli_home = prepare_cli_home(port, &token);
    seed_decoy(cli_home.path());
    let url = format!("{}/served", article.url);

    // Capture over HTTP with the token file; the fixture holds the worker's fetch
    // so the immediate response must still be pending.
    let created = capture(port, &token, &url);
    assert_eq!(created.status().as_u16(), 201);
    let item = read_json(created);
    let id = item["id"].as_str().expect("item id").to_owned();
    assert_eq!(item["state"], "inbox");
    assert_eq!(
        item["extraction_status"], "pending",
        "the capture response must not inline extraction"
    );

    article.release();
    let extracted = wait_for_extraction(port, &token, &id);
    assert_eq!(
        extracted["extraction_status"], "ok",
        "the headless worker must extract the capture"
    );
    assert_eq!(
        extracted["title"], "Served capture",
        "an explicit capture title is preserved"
    );
    assert_eq!(extracted["site"], "127.0.0.1");

    // A separate CLI home points at the server but holds a local decoy. HTTP must
    // win, so the server row appears and the decoy never does.
    let list = cli(cli_home.path()).arg("list").output().expect("run list");
    assert!(
        list.status.success(),
        "list stderr: {}",
        String::from_utf8_lossy(&list.stderr)
    );
    let stdout = String::from_utf8_lossy(&list.stdout);
    assert!(stdout.contains("Served capture"), "stdout: {stdout}");
    assert!(stdout.contains(&id[..8]), "stdout: {stdout}");
    assert!(stdout.contains("inbox"), "stdout: {stdout}");
    assert!(
        !stdout.contains("Decoy Local"),
        "the CLI home's local row must not appear over HTTP: {stdout}"
    );

    let search = cli(cli_home.path())
        .args(["search", "distinctive"])
        .output()
        .expect("run search");
    assert!(
        search.status.success(),
        "search stderr: {}",
        String::from_utf8_lossy(&search.stderr)
    );
    let stdout = String::from_utf8_lossy(&search.stdout);
    assert!(stdout.contains("Served capture"), "stdout: {stdout}");
    assert!(stdout.contains("[distinctive]"), "stdout: {stdout}");
    assert!(
        !stdout.contains("Decoy Local"),
        "search must read the server, not the CLI home: {stdout}"
    );

    // Triage through the CLI, then read the lane back through HTTP.
    let triaged = cli(cli_home.path())
        .args(["triage", &id, "--section", "Served Lane", "--est", "9"])
        .output()
        .expect("run triage");
    assert!(
        triaged.status.success(),
        "triage stderr: {}",
        String::from_utf8_lossy(&triaged.stderr)
    );
    let stdout = String::from_utf8_lossy(&triaged.stdout);
    assert!(stdout.contains("Served Lane"), "stdout: {stdout}");
    assert!(stdout.contains("est 9m"), "stdout: {stdout}");

    let queued = cli(cli_home.path())
        .args(["list", "--state", "queued", "--section", "Served Lane"])
        .output()
        .expect("run queued list");
    assert!(
        queued.status.success(),
        "queued stderr: {}",
        String::from_utf8_lossy(&queued.stderr)
    );
    let stdout = String::from_utf8_lossy(&queued.stdout);
    assert!(stdout.contains(&id[..8]), "stdout: {stdout}");
    assert!(stdout.contains("9m"), "stdout: {stdout}");

    // Stored content is readable after extraction.
    let content = agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/items/{id}/content"))
        .header("Authorization", bearer(&token))
        .call()
        .expect("content request");
    assert_eq!(content.status().as_u16(), 200);
    let content = read_json(content);
    assert!(
        content["html"]
            .as_str()
            .expect("html")
            .contains("distinctive needle"),
        "content: {content}"
    );
    assert!(content["text"]
        .as_str()
        .expect("text")
        .contains("distinctive needle"));
    assert!(
        content["word_count"].as_u64().expect("word count") > 0,
        "extracted text must have words"
    );

    // A duplicate never creates a second row and reports the existing id.
    let duplicate = capture(port, &token, &url);
    assert_eq!(duplicate.status().as_u16(), 409);
    let duplicate = read_json(duplicate);
    assert_eq!(error_code(&duplicate), "duplicate");
    assert_eq!(
        duplicate
            .pointer("/error/details/existing_item_id")
            .and_then(Value::as_str),
        Some(id.as_str())
    );

    // A forced duplicate returns the same item rather than inserting.
    let forced = agent()
        .post(format!("http://127.0.0.1:{port}/api/v1/items?force=true"))
        .header("Authorization", bearer(&token))
        .header("Content-Type", "application/json")
        .send(json!({ "url": url, "title": "Served capture" }).to_string())
        .expect("forced capture");
    assert_eq!(forced.status().as_u16(), 200);
    assert_eq!(read_json(forced)["id"], id);

    // Rotation on disk takes effect on the next serve start: old 403, new 200.
    serve.stop("-INT");
    assert!(!health(port), "the listener must be closed before restart");
    let old_token = token;
    let rotated = Token::rotate(home.path()).expect("rotate token on disk");
    let new_token = rotated.expose().to_owned();
    assert_ne!(old_token, new_token);

    let mut restarted = ServeProcess::spawn(home.path(), port);
    assert!(
        restarted.wait_for_health(Duration::from_secs(10)),
        "restarted serve must answer /health; stderr: {}",
        restarted.stderr_text()
    );
    let old = agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/items"))
        .header("Authorization", bearer(&old_token))
        .call()
        .expect("old token after restart");
    assert_eq!(old.status().as_u16(), 403, "the old token must be rejected");
    let fresh = agent()
        .get(format!("http://127.0.0.1:{port}/api/v1/items"))
        .header("Authorization", bearer(&new_token))
        .call()
        .expect("new token after restart");
    assert_eq!(fresh.status().as_u16(), 200, "the new token must work");

    // Stopping the server makes the CLI fall back to direct SQLite.
    restarted.stop("-TERM");
    assert!(!health(port), "the listener must be closed after shutdown");
    let fallback = cli(home.path()).arg("list").output().expect("run fallback");
    assert!(
        fallback.status.success(),
        "fallback stderr: {}",
        String::from_utf8_lossy(&fallback.stderr)
    );
    let stdout = String::from_utf8_lossy(&fallback.stdout);
    assert!(stdout.contains("Served capture"), "stdout: {stdout}");
    assert!(stdout.contains(&id[..8]), "stdout: {stdout}");
    assert!(
        home.path().join("lestuds.db").exists(),
        "the fallback reads the same server database"
    );
}
