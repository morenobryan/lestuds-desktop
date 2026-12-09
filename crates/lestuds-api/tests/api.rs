//! Contract tests for shared config and bearer-token files, bootstrapping and the
//! loopback API skeleton (auth, CORS, health and lifecycle).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeSet;
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use lestuds_api::{set_auto_file, start, ApiConfig, ApiHandle, ApiMode, ChangeEvent, ChangeKind};
use lestuds_core::{
    Clock, ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, Section, SectionId,
    SectionKind, SystemClock,
};
use lestuds_store::config::{Config, Token};
use lestuds_store::{Content, JobOutcome, Store};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::sync::{broadcast, RwLock};

const PAIRED_ORIGIN: &str = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const UNPAIRED_ORIGIN: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const WEB_ORIGIN: &str = "https://evil.example";
const WRONG_TOKEN: &str = "not-the-real-token";
const ALLOWED_METHODS: &str = "GET,POST,PATCH,OPTIONS";
const ALLOWED_HEADERS: &str = "Authorization,Content-Type";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into()
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

fn near_miss(token: &str) -> String {
    let first = token.chars().next().expect("token is not empty");
    let replacement = if first == 'A' { 'B' } else { 'A' };
    let mut changed = String::with_capacity(token.len());
    changed.push(replacement);
    changed.extend(token.chars().skip(1));
    changed
}

fn read_json(mut response: ureq::http::Response<ureq::Body>) -> serde_json::Value {
    let body = response.body_mut().read_to_string().expect("response body");
    serde_json::from_str(&body).expect("json body")
}

fn error_code(value: &serde_json::Value) -> &str {
    value
        .pointer("/error/code")
        .and_then(serde_json::Value::as_str)
        .expect("error code")
}

fn api_config_with(
    home: &Path,
    port: u16,
    customize: impl FnOnce(&mut Config, &Store),
) -> (ApiConfig, String) {
    let mut config = Config::load(home).expect("config");
    config.paired_origins.push(PAIRED_ORIGIN.to_string());

    let token = Token::load_or_create(home).expect("token");
    let exposed = token.expose().to_string();

    let mut store = Store::open(&home.join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    customize(&mut config, &store);
    config.save(home).expect("save config");
    let (events, _receiver) = broadcast::channel(16);

    let config = ApiConfig {
        home: home.to_path_buf(),
        store: Arc::new(store),
        port,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(config)),
        config_lock: Arc::new(tokio::sync::Mutex::new(())),
        events,
        extraction_gate: lestuds_api::ExtractionGate::default(),
        extraction_trigger: Arc::new(tokio::sync::Notify::new()),
        mode: ApiMode::Desktop,
        pairing: None,
        command_timeout: lestuds_api::COMMAND_TIMEOUT,
        canonical_port: None,
    };
    (config, exposed)
}

fn api_config(home: &Path, port: u16) -> (ApiConfig, String) {
    api_config_with(home, port, |_, _| {})
}

fn start_api_with_port(port: u16) -> (tempfile::TempDir, ApiHandle, String) {
    let home = tempfile::tempdir().expect("tempdir");
    let (config, token) = api_config(home.path(), port);
    let handle = start(config).expect("start api");
    (home, handle, token)
}

fn start_api() -> (tempfile::TempDir, ApiHandle, String) {
    start_api_with_port(0)
}

fn start_api_custom(
    customize: impl FnOnce(&mut Config, &Store),
) -> (tempfile::TempDir, ApiHandle, String) {
    let home = tempfile::tempdir().expect("tempdir");
    let (config, token) = api_config_with(home.path(), 0, customize);
    let handle = start(config).expect("start api");
    (home, handle, token)
}

fn base(handle: &ApiHandle) -> String {
    format!("http://{}", handle.addr)
}

fn items_url(handle: &ApiHandle) -> String {
    format!("{}/api/v1/items", base(handle))
}

fn health_url(handle: &ApiHandle) -> String {
    format!("{}/api/v1/health", base(handle))
}

fn authorized_get(handle: &ApiHandle, token: &str, path: &str) -> ureq::http::Response<ureq::Body> {
    agent()
        .get(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .call()
        .expect("authorized get")
}

fn authorized_post_json(
    handle: &ApiHandle,
    token: &str,
    path: &str,
    body: &serde_json::Value,
) -> ureq::http::Response<ureq::Body> {
    agent()
        .post(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .expect("authorized post")
}

fn create_section(
    handle: &ApiHandle,
    token: &str,
    name: &str,
    kind: Option<&str>,
) -> serde_json::Value {
    let mut body = serde_json::json!({ "name": name });
    if let Some(kind) = kind {
        body["kind"] = serde_json::Value::String(kind.to_string());
    }
    let response = authorized_post_json(handle, token, "/api/v1/sections", &body);
    assert_eq!(response.status(), 201, "create section {name}");
    read_json(response)
}

fn capture_item(
    handle: &ApiHandle,
    token: &str,
    path: &str,
    body: &serde_json::Value,
) -> (u16, serde_json::Value) {
    let response = authorized_post_json(handle, token, path, body);
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

fn toggle_auto_file(home: &Path, handle: &ApiHandle, enabled: bool) {
    block_on(set_auto_file(
        home,
        &handle.config,
        &handle.config_lock,
        enabled,
    ))
    .expect("set auto-file");
}

fn item_id_of(body: &serde_json::Value) -> ItemId {
    body["id"]
        .as_str()
        .expect("item id")
        .parse()
        .expect("item id uuid")
}

fn section_id_of(body: &serde_json::Value) -> SectionId {
    body["id"]
        .as_str()
        .expect("section id")
        .parse()
        .expect("section id uuid")
}

fn section_count(handle: &ApiHandle, token: &str) -> usize {
    read_json(authorized_get(handle, token, "/api/v1/sections"))
        .as_array()
        .expect("sections array")
        .len()
}

fn assert_no_event(receiver: &mut broadcast::Receiver<ChangeEvent>) {
    assert!(
        matches!(
            receiver.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ),
        "a failed action must not emit a change event"
    );
}

fn assert_event(
    receiver: &mut broadcast::Receiver<ChangeEvent>,
    kind: ChangeKind,
    item: ItemId,
) -> ChangeEvent {
    match receiver.try_recv() {
        Ok(event) => {
            assert_eq!(event.kind, kind, "expected a {kind:?} event");
            assert_eq!(event.item_id, Some(item), "event must target the item");
            event
        }
        Err(error) => panic!("expected a {kind:?} event, got {error}"),
    }
}

fn authorized_post_raw(
    handle: &ApiHandle,
    token: &str,
    path: &str,
    content_type: Option<&str>,
    body: &str,
) -> ureq::http::Response<ureq::Body> {
    let mut request = agent()
        .post(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token));
    if let Some(content_type) = content_type {
        request = request.header("Content-Type", content_type);
    }
    request.send(body).expect("authorized raw post")
}

fn authorized_patch_json(
    handle: &ApiHandle,
    token: &str,
    path: &str,
    body: &serde_json::Value,
) -> ureq::http::Response<ureq::Body> {
    agent()
        .patch(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .expect("authorized patch")
}

fn authorized_patch_raw(
    handle: &ApiHandle,
    token: &str,
    path: &str,
    body: &str,
) -> ureq::http::Response<ureq::Body> {
    agent()
        .patch(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(body)
        .expect("authorized raw patch")
}

/// Capture a URL through the API and return the created item body.
fn capture_with(handle: &ApiHandle, token: &str, body: &serde_json::Value) -> serde_json::Value {
    let (status, item) = capture_item(handle, token, "/api/v1/items", body);
    assert_eq!(status, 201, "capture {body}");
    item
}

fn parse_timestamp(value: &serde_json::Value) -> OffsetDateTime {
    OffsetDateTime::parse(value.as_str().expect("timestamp string"), &Rfc3339).expect("rfc3339")
}

#[test]
fn binds_an_ephemeral_loopback_address() {
    let (_home, handle, _token) = start_api();
    assert_eq!(handle.addr.ip().to_string(), "127.0.0.1");
    assert_ne!(handle.addr.port(), 0);
}

#[test]
fn health_is_public_and_reports_the_version() {
    let (_home, handle, _token) = start_api();
    let response = agent()
        .get(health_url(&handle))
        .call()
        .expect("health request");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("application/json")
    );
    let body = read_json(response);
    let object = body.as_object().expect("health object");
    let keys: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(keys, BTreeSet::from(["status", "version"]));
    assert_eq!(body["status"], "ok");
    assert!(
        body["version"]
            .as_str()
            .is_some_and(|version| !version.is_empty()),
        "health must report a version"
    );
}

#[test]
fn authenticated_routes_require_a_bearer_token() {
    let (_home, handle, token) = start_api();
    let request = agent();

    let response = request
        .get(items_url(&handle))
        .call()
        .expect("missing token request");
    assert_eq!(response.status(), 401);
    assert_eq!(error_code(&read_json(response)), "unauthorized");

    let response = request
        .get(items_url(&handle))
        .header("Authorization", bearer(WRONG_TOKEN))
        .call()
        .expect("wrong token request");
    assert_eq!(response.status(), 403);
    assert_eq!(error_code(&read_json(response)), "invalid_token");

    let response = request
        .get(items_url(&handle))
        .header("Authorization", bearer(&near_miss(&token)))
        .call()
        .expect("same-length near-miss token request");
    assert_eq!(response.status(), 403);
    assert_eq!(error_code(&read_json(response)), "invalid_token");

    let response = request
        .get(items_url(&handle))
        .header("Authorization", "Basic abc")
        .call()
        .expect("malformed scheme request");
    assert_eq!(response.status(), 401);

    let response = request
        .get(items_url(&handle))
        .header("Authorization", bearer(&token))
        .call()
        .expect("authorized request");
    assert_eq!(response.status(), 200);
    assert_eq!(
        read_json(response),
        serde_json::json!({ "items": [], "next": null })
    );
}

#[test]
fn paired_extension_origin_gets_cors_headers() {
    let (_home, handle, token) = start_api();
    let response = agent()
        .get(items_url(&handle))
        .header("Origin", PAIRED_ORIGIN)
        .header("Authorization", bearer(&token))
        .call()
        .expect("paired origin request");

    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(PAIRED_ORIGIN)
    );
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-methods")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_METHODS)
    );
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-headers")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_HEADERS)
    );
    assert!(
        response
            .headers()
            .get_all("access-control-allow-origin")
            .iter()
            .all(|value| value != "*"),
        "CORS must never use a wildcard"
    );
}

#[test]
fn preflight_only_succeeds_for_paired_origins() {
    let (_home, handle, _token) = start_api();
    let request = agent();

    let response = request
        .options(items_url(&handle))
        .header("Origin", PAIRED_ORIGIN)
        .header("Access-Control-Request-Method", "POST")
        .call()
        .expect("paired preflight");
    assert_eq!(response.status(), 204);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(PAIRED_ORIGIN)
    );
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-methods")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_METHODS)
    );
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-headers")
            .and_then(|value| value.to_str().ok()),
        Some(ALLOWED_HEADERS)
    );

    let response = request
        .options(items_url(&handle))
        .header("Origin", WEB_ORIGIN)
        .header("Access-Control-Request-Method", "POST")
        .call()
        .expect("web preflight");
    assert_eq!(response.status(), 403);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "rejected origins get no CORS grant"
    );
}

#[test]
fn web_origin_cannot_use_authenticated_routes() {
    let (_home, handle, token) = start_api();
    let request = agent();

    let response = request
        .get(items_url(&handle))
        .header("Origin", WEB_ORIGIN)
        .call()
        .expect("web origin without token");
    assert_eq!(response.status(), 403);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "web origins get no CORS grant"
    );
    assert_eq!(error_code(&read_json(response)), "origin_not_allowed");

    let response = request
        .get(items_url(&handle))
        .header("Origin", WEB_ORIGIN)
        .header("Authorization", bearer(&token))
        .call()
        .expect("web origin request");
    assert_eq!(response.status(), 403);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "web origins get no CORS grant"
    );
    assert_eq!(error_code(&read_json(response)), "origin_not_allowed");

    let response = request
        .get(health_url(&handle))
        .header("Origin", WEB_ORIGIN)
        .call()
        .expect("public health request");
    assert_eq!(response.status(), 200);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "public health still grants no CORS to web origins"
    );
}

#[test]
fn unpaired_extension_origin_is_rejected_without_cors() {
    let (_home, handle, token) = start_api();
    let request = agent();

    let response = request
        .get(items_url(&handle))
        .header("Origin", UNPAIRED_ORIGIN)
        .header("Authorization", bearer(&token))
        .call()
        .expect("unpaired extension request");
    assert_eq!(response.status(), 403);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "unpaired extension origins get no CORS grant"
    );
    assert_eq!(error_code(&read_json(response)), "origin_not_allowed");

    let response = request
        .options(items_url(&handle))
        .header("Origin", UNPAIRED_ORIGIN)
        .header("Access-Control-Request-Method", "GET")
        .call()
        .expect("unpaired extension preflight");
    assert_eq!(response.status(), 403);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "unpaired extension preflights get no CORS grant"
    );
}

#[test]
fn paired_origin_keeps_cors_headers_on_auth_errors() {
    let (_home, handle, token) = start_api();
    let request = agent();

    let response = request
        .get(items_url(&handle))
        .header("Origin", PAIRED_ORIGIN)
        .call()
        .expect("paired origin without token");
    assert_eq!(response.status(), 401);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(PAIRED_ORIGIN)
    );

    let response = request
        .get(items_url(&handle))
        .header("Origin", PAIRED_ORIGIN)
        .header("Authorization", bearer(&near_miss(&token)))
        .call()
        .expect("paired origin with wrong token");
    assert_eq!(response.status(), 403);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(PAIRED_ORIGIN)
    );
}

#[test]
fn pair_routes_bypass_bearer_auth_in_a_no_pairing_fixture() {
    let (_home, handle, _token) = start_api();
    let response = agent()
        .post(format!("{}/api/v1/pair/requests", base(&handle)))
        .header("Origin", PAIRED_ORIGIN)
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": "lestuds for Chrome" }).to_string())
        .expect("pair request");
    assert_eq!(
        response.status(),
        503,
        "a token-free pair request must reach the route, not fail auth"
    );
    assert_eq!(error_code(&read_json(response)), "pairing_unavailable");
}

#[test]
fn malformed_pair_json_uses_the_api_error_envelope() {
    let (_home, handle, _token) = start_api();
    let response = agent()
        .post(format!("{}/api/v1/pair/requests", base(&handle)))
        .header("Origin", PAIRED_ORIGIN)
        .header("Content-Type", "application/json")
        .send("{".to_string())
        .expect("pair request");
    assert_eq!(response.status(), 400);
    assert_eq!(error_code(&read_json(response)), "invalid_json");
}

#[test]
fn bind_conflict_returns_a_clear_error() {
    let home = tempfile::tempdir().expect("tempdir");
    let blocker = TcpListener::bind(("127.0.0.1", 0)).expect("blocker");
    let port = blocker.local_addr().expect("blocker addr").port();
    let (config, _token) = api_config(home.path(), port);

    let error = start(config).err().expect("bind must fail");
    let message = error.to_string();
    assert!(message.contains("127.0.0.1"), "message: {message}");
    assert!(message.contains(&port.to_string()), "message: {message}");
}

#[test]
fn shutdown_closes_the_listener() {
    let (_home, handle, _token) = start_api();
    let addr = handle.addr;
    let request = agent();

    request
        .get(format!("http://{addr}/api/v1/health"))
        .call()
        .expect("health before shutdown");

    handle.shutdown();

    let result = request.get(format!("http://{addr}/api/v1/health")).call();
    assert!(result.is_err(), "listener must be closed after shutdown");
}

#[test]
fn dropping_the_handle_closes_the_listener() {
    let (_home, handle, _token) = start_api();
    let addr = handle.addr;

    drop(handle);

    let result = agent().get(format!("http://{addr}/api/v1/health")).call();
    assert!(result.is_err(), "drop must close the listener");
}

#[test]
fn change_event_bus_is_shared_with_the_handle() {
    let (_home, handle, _token) = start_api();
    let mut receiver = handle.events.subscribe();
    let event = ChangeEvent {
        kind: ChangeKind::Captured,
        item_id: Some(ItemId::new()),
        section_id: None,
    };

    handle.events.send(event.clone()).expect("broadcast event");
    assert_eq!(receiver.blocking_recv().expect("receive event"), event);
}

#[test]
fn a_capture_from_a_second_client_emits_one_change_event() {
    let (_home, handle, token) = start_api();
    let mut events = handle.events.subscribe();

    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/second-client",
            "title": "Second client",
        }),
    );
    let id = item_id_of(&captured);

    assert_event(&mut events, ChangeKind::Captured, id);
    assert_no_event(&mut events);
}

#[test]
fn sections_create_list_and_reject_duplicates() {
    let (_home, handle, token) = start_api();
    let request = agent();

    let list = authorized_get(&handle, &token, "/api/v1/sections");
    assert_eq!(list.status(), 200);
    assert_eq!(read_json(list), serde_json::json!([]));

    let mut receiver = handle.events.subscribe();
    let created = create_section(&handle, &token, "Reading", None);
    assert_eq!(created["name"], "Reading");
    assert_eq!(created["kind"], "evergreen");
    assert_eq!(created["position"], 0);
    assert_eq!(created["is_focus"], false);
    let section_id = section_id_of(&created);

    let event = receiver.blocking_recv().expect("section event");
    assert_eq!(event.kind, ChangeKind::SectionCreated);
    assert_eq!(event.section_id, Some(section_id));

    let fast = create_section(&handle, &token, "News", Some("fast-moving"));
    assert_eq!(fast["kind"], "fast-moving");

    let list = authorized_get(&handle, &token, "/api/v1/sections");
    assert_eq!(list.status(), 200);
    let listed = read_json(list);
    let names: Vec<&str> = listed
        .as_array()
        .expect("sections array")
        .iter()
        .filter_map(|section| section["name"].as_str())
        .collect();
    assert_eq!(names, ["Reading", "News"]);

    let duplicate = authorized_post_json(
        &handle,
        &token,
        "/api/v1/sections",
        &serde_json::json!({ "name": "  reading  " }),
    );
    assert_eq!(duplicate.status(), 409);
    assert_eq!(error_code(&read_json(duplicate)), "duplicate_section");

    let empty = authorized_post_json(
        &handle,
        &token,
        "/api/v1/sections",
        &serde_json::json!({ "name": "   " }),
    );
    assert_eq!(empty.status(), 400);
    assert_eq!(error_code(&read_json(empty)), "invalid_section_name");

    // The canonical listing shape is a JSON array of full section objects.
    let list = authorized_get(&handle, &token, "/api/v1/sections");
    let listed = read_json(list);
    let first = &listed.as_array().expect("sections array")[0];
    let keys: BTreeSet<&str> = first
        .as_object()
        .expect("section object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["id", "name", "kind", "position", "is_focus", "colour"])
    );

    // Explicitly exercise the request builder so the unused import is meaningful.
    let direct = request
        .get(format!("{}/api/v1/sections", base(&handle)))
        .header("Authorization", bearer(&token))
        .call()
        .expect("direct sections get");
    assert_eq!(direct.status(), 200);
}

#[test]
#[allow(clippy::too_many_lines)]
fn item_pages_combine_filters_cursors_and_since() {
    let (_home, handle, token) = start_api();
    let alpha = section_id_of(&create_section(&handle, &token, "Alpha", None));
    let beta = section_id_of(&create_section(&handle, &token, "Beta", None));

    let mut last_updated = String::new();
    for (index, title) in ["A1", "A2", "A3"].iter().enumerate() {
        let (status, item) = capture_item(
            &handle,
            &token,
            "/api/v1/items",
            &serde_json::json!({
                "url": format!("https://example.com/alpha/{index}"),
                "title": title,
                "section_name": "Alpha",
            }),
        );
        assert_eq!(status, 201);
        assert_eq!(item["section_id"], alpha.to_string());
        last_updated = item["updated_at"].as_str().expect("updated_at").to_string();
        std::thread::sleep(Duration::from_millis(2));
    }
    let (_, beta_item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/beta/1",
            "title": "B1",
            "section_name": "Beta",
        }),
    );
    assert_eq!(beta_item["section_id"], beta.to_string());
    let (_, inbox_item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/inbox/1",
            "title": "Inbox only",
        }),
    );
    assert_eq!(inbox_item["state"], "inbox");

    let first = authorized_get(
        &handle,
        &token,
        &format!("/api/v1/items?state=queued&section={alpha}&limit=2"),
    );
    assert_eq!(first.status(), 200);
    let page = read_json(first);
    let keys: BTreeSet<&str> = page
        .as_object()
        .expect("page object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["items", "next"]));
    let mut first_ids: Vec<String> = page["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| {
            assert_eq!(item["state"], "queued");
            assert_eq!(item["section_id"], alpha.to_string());
            item["id"].as_str().expect("id").to_string()
        })
        .collect();
    assert_eq!(first_ids.len(), 2);
    let cursor = page["next"].as_str().expect("next cursor").to_string();

    let second = authorized_get(
        &handle,
        &token,
        &format!("/api/v1/items?state=queued&section={alpha}&limit=2&cursor={cursor}"),
    );
    assert_eq!(second.status(), 200);
    let page = read_json(second);
    let second_ids: Vec<String> = page["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| item["id"].as_str().expect("id").to_string())
        .collect();
    assert_eq!(second_ids.len(), 1);
    assert_eq!(page["next"], serde_json::Value::Null);
    first_ids.extend(second_ids);
    first_ids.sort_unstable();
    first_ids.dedup();
    assert_eq!(first_ids.len(), 3, "no item repeats across pages");

    let inbox = authorized_get(&handle, &token, "/api/v1/items?state=inbox");
    let inbox_page = read_json(inbox);
    let inbox_items = inbox_page["items"].as_array().expect("items");
    assert_eq!(inbox_items.len(), 1);
    assert_eq!(inbox_items[0]["title"], "Inbox only");

    std::thread::sleep(Duration::from_millis(2));
    let (_, newest) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/alpha/4",
            "title": "A4",
            "section_name": "Alpha",
        }),
    );
    assert_eq!(newest["state"], "queued");
    let since = authorized_get(
        &handle,
        &token,
        &format!("/api/v1/items?section={alpha}&since={last_updated}"),
    );
    assert_eq!(since.status(), 200);
    let since_page = read_json(since);
    let since_titles: Vec<&str> = since_page["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["title"].as_str())
        .collect();
    assert_eq!(since_titles, ["A4"]);

    let invalid = authorized_get(&handle, &token, "/api/v1/items?section=not-a-uuid");
    assert_eq!(invalid.status(), 400);
    assert_eq!(error_code(&read_json(invalid)), "invalid_section");

    let bad_cursor = authorized_get(&handle, &token, "/api/v1/items?cursor=not-a-cursor");
    assert_eq!(bad_cursor.status(), 400);
    assert_eq!(error_code(&read_json(bad_cursor)), "invalid_cursor");
}

#[test]
fn search_returns_hits_with_filters_and_ignores_cursor() {
    let (_home, handle, token) = start_api();
    let alpha = section_id_of(&create_section(&handle, &token, "Alpha", None));

    let (_, queued) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/rust/queued",
            "title": "Rust ownership in depth",
            "section_name": "Alpha",
        }),
    );
    assert_eq!(queued["state"], "queued");
    let (_, inbox) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/rust/inbox",
            "title": "Rust async runtimes",
        }),
    );
    assert_eq!(inbox["state"], "inbox");

    let all = authorized_get(&handle, &token, "/api/v1/items?q=rust&limit=1");
    assert_eq!(all.status(), 200);
    let page = read_json(all);
    let keys: BTreeSet<&str> = page
        .as_object()
        .expect("search page")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["items", "next"]));
    assert_eq!(page["next"], serde_json::Value::Null);
    let hits = page["items"].as_array().expect("hits");
    assert_eq!(hits.len(), 1, "limit applied to hits");
    let hit_keys: BTreeSet<&str> = hits[0]
        .as_object()
        .expect("hit object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(hit_keys, BTreeSet::from(["item", "snippet", "score"]));
    assert!(hits[0]["snippet"].is_string());
    assert!(hits[0]["score"].is_number());
    assert!(hits[0]["item"]["title"]
        .as_str()
        .is_some_and(|title| title.contains("Rust")));

    let filtered = authorized_get(
        &handle,
        &token,
        &format!("/api/v1/items?q=rust&section={alpha}"),
    );
    assert_eq!(filtered.status(), 200);
    let filtered = read_json(filtered);
    let hits = filtered["items"].as_array().expect("hits");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["item"]["section_id"], alpha.to_string());

    let inbox_only = authorized_get(&handle, &token, "/api/v1/items?q=rust&state=inbox");
    let inbox_only = read_json(inbox_only);
    let hits = inbox_only["items"].as_array().expect("hits");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["item"]["state"], "inbox");

    let ignored = authorized_get(
        &handle,
        &token,
        "/api/v1/items?q=rust&since=2999-01-01T00:00:00Z&cursor=not-a-cursor",
    );
    assert_eq!(ignored.status(), 200);
    let ignored = read_json(ignored);
    assert_eq!(ignored["next"], serde_json::Value::Null);
    assert_ne!(ignored["items"].as_array().expect("hits").len(), 0);

    let blank = authorized_get(&handle, &token, "/api/v1/items?q=%20%20");
    assert_eq!(blank.status(), 200);
    let blank = read_json(blank);
    let keys: BTreeSet<&str> = blank
        .as_object()
        .expect("search page")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["items", "next"]));
    assert!(
        blank["items"].as_array().expect("items").is_empty(),
        "a present-but-empty q returns the hit shape with no hits"
    );
    assert_eq!(blank["next"], serde_json::Value::Null);
}

#[test]
fn capture_persists_metadata_and_files_at_the_end_of_its_estimate_group() {
    let (home, handle, token) = start_api();
    let mut receiver = handle.events.subscribe();

    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://Example.com/story/?utm_source=newsletter#top",
            "title": "A talk",
            "byline": "Ada Lovelace",
            "site": "Example",
            "medium": "video",
            "total_minutes": 42,
            "est_minutes": 30,
            "section_name": "Talks",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(item["url"], "https://example.com/story");
    assert_eq!(item["title"], "A talk");
    assert_eq!(item["byline"], "Ada Lovelace");
    assert_eq!(item["site"], "Example");
    assert_eq!(item["medium"], "video");
    assert_eq!(item["total_minutes"], 42);
    assert_eq!(item["est_minutes"], 30);
    assert_eq!(item["state"], "queued");
    let section_id = item["section_id"].as_str().expect("section id");

    let event = receiver.blocking_recv().expect("capture event");
    assert_eq!(event.kind, ChangeKind::Captured);
    assert_eq!(event.item_id, Some(item_id_of(&item)));

    let sections = read_json(authorized_get(&handle, &token, "/api/v1/sections"));
    let talks = sections
        .as_array()
        .expect("sections")
        .iter()
        .find(|section| section["name"] == "Talks")
        .expect("created section");
    assert_eq!(talks["kind"], "evergreen");

    std::thread::sleep(Duration::from_millis(2));
    let (status, second) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/second-talk",
            "title": "Second talk",
            "section_id": section_id,
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(second["section_id"], section_id);
    // The first capture is estimated and the second is not, so they sit in
    // different display groups; each lands at the end of its own group and the
    // unestimated capture therefore displays after the estimated one.
    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    let section_id: SectionId = section_id.parse().expect("section uuid");
    let lane_items = store.lane_items(section_id).expect("lane items");
    assert_eq!(
        lane_items.last().map(|row| row.id),
        Some(item_id_of(&second)),
        "the second capture is last in lane order"
    );
}

#[test]
fn invalid_named_capture_creates_no_section_and_emits_nothing() {
    let (_home, handle, token) = start_api();
    let mut receiver = handle.events.subscribe();

    let (status, error) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "not a url",
            "title": "Bad URL",
            "section_name": "Never Created",
        }),
    );

    assert_eq!(status, 400);
    assert_eq!(error_code(&error), "invalid_url");
    assert_eq!(
        section_count(&handle, &token),
        0,
        "validation failure must not create the named section"
    );
    assert_no_event(&mut receiver);
}

#[test]
fn duplicate_named_capture_creates_no_section_and_emits_nothing() {
    let (_home, handle, token) = start_api();
    let (status, _first) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/named-duplicate",
            "title": "Original",
        }),
    );
    assert_eq!(status, 201);
    let mut receiver = handle.events.subscribe();
    let before = section_count(&handle, &token);

    let (status, error) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://Example.com/named-duplicate/?utm_source=mail#top",
            "title": "Duplicate",
            "section_name": "Never Created",
        }),
    );

    assert_eq!(status, 409);
    assert_eq!(error_code(&error), "duplicate");
    assert_eq!(
        section_count(&handle, &token),
        before,
        "a duplicate must not create the named section"
    );
    assert_no_event(&mut receiver);
}

#[test]
fn successful_named_capture_creates_one_section_and_emits_capture() {
    let (_home, handle, token) = start_api();
    let mut receiver = handle.events.subscribe();

    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/named-success",
            "title": "Named success",
            "section_name": "Named Lane",
        }),
    );

    assert_eq!(status, 201);
    assert_eq!(item["state"], "queued");
    assert_eq!(
        section_count(&handle, &token),
        1,
        "the successful capture creates exactly one section"
    );
    let created = item["section_id"].as_str().expect("section id");
    let listed = read_json(authorized_get(&handle, &token, "/api/v1/sections"));
    assert!(listed
        .as_array()
        .expect("sections")
        .iter()
        .any(|section| section["name"] == "Named Lane" && section["id"] == created));

    let event = receiver.blocking_recv().expect("capture event");
    assert_eq!(event.kind, ChangeKind::Captured);
    assert_eq!(event.item_id, Some(item_id_of(&item)));
}

#[test]
fn captures_land_in_the_inbox_unless_auto_file_defaults_apply() {
    let (_home, handle, token) = start_api();
    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/no-section",
            "title": "No section",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(item["state"], "inbox");
    assert_eq!(item["section_id"], serde_json::Value::Null);

    let lane = Section {
        id: SectionId::new(),
        name: "Auto Lane".to_string(),
        kind: SectionKind::Evergreen,
        position: 0,
        is_focus: false,
        colour: None,
    };
    let expected = lane.id;
    let (_home, handle, token) = start_api_custom(move |config, store| {
        store.insert_section(&lane).expect("lane");
        config.auto_file_captures = true;
        config.default_section_id = Some(expected);
    });
    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/auto-filed",
            "title": "Auto filed",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(item["state"], "queued");
    assert_eq!(item["section_id"], expected.to_string());

    let stale = SectionId::new();
    let (home, handle, token) = start_api_custom(move |config, _store| {
        config.auto_file_captures = true;
        config.default_section_id = Some(stale);
    });
    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/stale-default",
            "title": "Stale default",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(item["state"], "inbox");
    assert_eq!(item["section_id"], serde_json::Value::Null);
    let reloaded = Config::load(home.path()).expect("config");
    assert_eq!(
        reloaded.default_section_id, None,
        "a stale default is cleared"
    );
}

#[test]
fn explicit_capture_updates_the_auto_file_default_for_later_captures() {
    let (home, handle, token) = start_api_custom(|config, _store| {
        config.auto_file_captures = true;
    });

    let (status, first) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/explicit-default",
            "title": "Explicit lane",
            "section_name": "Last Used",
        }),
    );
    assert_eq!(status, 201);
    let section: SectionId = first["section_id"]
        .as_str()
        .expect("section id")
        .parse()
        .expect("section uuid");
    let saved = Config::load(home.path()).expect("config");
    assert_eq!(
        saved.default_section_id,
        Some(section),
        "a successful explicit lane assignment becomes the last-used default"
    );

    let (status, later) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/auto-after-explicit",
            "title": "Auto filed",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(later["state"], "queued");
    assert_eq!(
        later["section_id"],
        section.to_string(),
        "auto-file uses the lane remembered from the explicit capture"
    );
}

#[test]
fn auto_file_off_ignores_a_configured_default_section() {
    let lane = Section {
        id: SectionId::new(),
        name: "Configured".to_string(),
        kind: SectionKind::Evergreen,
        position: 0,
        is_focus: false,
        colour: None,
    };
    let expected = lane.id;
    let (_home, handle, token) = start_api_custom(move |config, store| {
        store.insert_section(&lane).expect("lane");
        config.auto_file_captures = false;
        config.default_section_id = Some(expected);
    });

    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/auto-off",
            "title": "Stays in inbox",
        }),
    );

    assert_eq!(status, 201);
    assert_eq!(item["state"], "inbox");
    assert_eq!(item["section_id"], serde_json::Value::Null);
}

#[test]
fn toggling_auto_file_changes_capture_routing_and_persists() {
    let (home, handle, token) = start_api_custom(|config, _store| {
        config.auto_file_captures = false;
    });

    let (status, first) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/toggle-explicit",
            "title": "Explicit",
            "section_name": "Toggle Lane",
        }),
    );
    assert_eq!(status, 201);
    let section = first["section_id"]
        .as_str()
        .expect("section id")
        .to_string();

    toggle_auto_file(home.path(), &handle, true);
    let (status, auto) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/toggle-auto",
            "title": "Auto",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(auto["state"], "queued");
    assert_eq!(auto["section_id"], section);

    toggle_auto_file(home.path(), &handle, false);
    let (status, inbox) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/toggle-inbox",
            "title": "Inbox",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(inbox["state"], "inbox");
    assert_eq!(inbox["section_id"], serde_json::Value::Null);

    let stored = Config::load(home.path()).expect("reload config");
    assert!(!stored.auto_file_captures);
}

#[test]
fn manual_captures_are_limited_to_books_and_projects() {
    let (_home, handle, token) = start_api();

    let (status, book) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({ "title": "Deep Work", "medium": "book" }),
    );
    assert_eq!(status, 201);
    assert_eq!(book["medium"], "book");
    assert_eq!(book["url"], serde_json::Value::Null);
    assert_eq!(book["state"], "inbox");

    let (status, project) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "title": "Build a shed",
            "medium": "project",
            "section_name": "Projects",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(project["medium"], "project");
    assert_eq!(project["state"], "queued");

    let (status, course) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "title": "Rust 101",
            "medium": "course",
            "section_name": "Projects",
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(course["medium"], "course");
    assert_eq!(course["state"], "queued");

    let article = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({ "title": "No URL article" }),
    );
    assert_eq!(article.status(), 400);
    assert_eq!(error_code(&read_json(article)), "invalid_item");

    let paper = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({ "title": "No URL paper", "medium": "paper" }),
    );
    assert_eq!(paper.status(), 400);
    assert_eq!(error_code(&read_json(paper)), "invalid_item");

    let untitled = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({ "medium": "book" }),
    );
    assert_eq!(untitled.status(), 400);
    assert_eq!(error_code(&read_json(untitled)), "invalid_item");
}

#[test]
fn duplicate_captures_return_the_existing_item_with_details() {
    let (_home, handle, token) = start_api();
    let (status, first) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/duplicate",
            "title": "Original",
        }),
    );
    assert_eq!(status, 201);
    let existing = item_id_of(&first);

    let duplicate = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://Example.com/duplicate/?utm_source=mail#section",
            "title": "Different title",
        }),
    );
    assert_eq!(duplicate.status(), 409);
    let error = read_json(duplicate);
    assert_eq!(error_code(&error), "duplicate");
    assert_eq!(
        error["error"]["details"]["existing_item_id"],
        existing.to_string()
    );
    assert!(error["error"]["message"]
        .as_str()
        .is_some_and(|message| !message.is_empty()));
    let error_keys: BTreeSet<&str> = error
        .as_object()
        .expect("error envelope")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(error_keys, BTreeSet::from(["error"]));
    let detail_keys: BTreeSet<&str> = error["error"]["details"]
        .as_object()
        .expect("details")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(detail_keys, BTreeSet::from(["existing_item_id"]));

    let items = read_json(authorized_get(&handle, &token, "/api/v1/items"));
    assert_eq!(items["items"].as_array().expect("items").len(), 1);
}

#[test]
fn force_capture_returns_the_existing_item_and_rearms_a_dead_job() {
    let (home, handle, token) = start_api();
    let (status, first) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/rearm",
            "title": "Rearm me",
        }),
    );
    assert_eq!(status, 201);
    let id = item_id_of(&first);

    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    let now = SystemClock.now();
    let job = store.claim_job(now).expect("claim").expect("extract job");
    assert_eq!(job.item_id, Some(id));
    let outcome = store
        .fail_job(job.id, "boom", now, 1)
        .expect("dead-letter job");
    assert_eq!(outcome, JobOutcome::Dead);
    let (state, _) = store.extraction_state(id).expect("state");
    assert_eq!(state, ExtractionStatus::Failed);

    let mut receiver = handle.events.subscribe();
    let sections_before = section_count(&handle, &token);

    let (status, forced) = capture_item(
        &handle,
        &token,
        "/api/v1/items?force=true",
        &serde_json::json!({
            "url": "https://example.com/rearm",
            "title": "Rearm me",
            "section_name": "Never Created",
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(item_id_of(&forced), id);
    assert_eq!(forced["title"], "Rearm me");
    assert_eq!(forced["section_id"], serde_json::Value::Null);
    assert_eq!(
        section_count(&handle, &token),
        sections_before,
        "a forced duplicate must not create the named section"
    );
    let event = receiver.blocking_recv().expect("forced capture event");
    assert_eq!(event.kind, ChangeKind::Captured);
    assert_eq!(event.item_id, Some(id));
    let (state, _) = store.extraction_state(id).expect("state after force");
    assert_eq!(state, ExtractionStatus::Pending);
    let rearmed = store
        .claim_job(SystemClock.now())
        .expect("claim rearmed")
        .expect("live extract job");
    assert_eq!(rearmed.item_id, Some(id));
    assert_eq!(rearmed.attempts, 0);
}

#[test]
fn concurrent_captures_of_one_url_create_one_row_and_one_job() {
    let (home, handle, token) = start_api();
    let url = format!("{}/api/v1/items", base(&handle));
    let body = serde_json::json!({
        "url": "https://example.com/race",
        "title": "Race",
    })
    .to_string();
    let barrier = Arc::new(Barrier::new(4));

    let statuses: Vec<u16> = std::thread::scope(|scope| {
        let mut threads = Vec::new();
        for _ in 0..4 {
            let url = url.clone();
            let token = token.clone();
            let body = body.clone();
            let barrier = Arc::clone(&barrier);
            threads.push(scope.spawn(move || {
                barrier.wait();
                agent()
                    .post(&url)
                    .header("Authorization", bearer(&token))
                    .header("Content-Type", "application/json")
                    .send(body.as_str())
                    .expect("concurrent capture")
                    .status()
                    .as_u16()
            }));
        }
        threads
            .into_iter()
            .map(|thread| thread.join().expect("thread"))
            .collect()
    });

    let mut sorted = statuses;
    sorted.sort_unstable();
    assert_eq!(sorted, [201, 409, 409, 409]);
    let page = read_json(authorized_get(&handle, &token, "/api/v1/items"));
    let items = page["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    let id = item_id_of(&items[0]);

    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    let live_jobs: i64 = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT count(*) FROM jobs WHERE item_id = ?1 AND kind = 'extract' \
                 AND run_after != ?2",
                [id.to_string(), lestuds_store::DEAD_RUN_AFTER.to_string()],
                |row| row.get(0),
            )
        })
        .expect("count live extract jobs");
    assert_eq!(live_jobs, 1, "exactly one live extraction job");
}

#[test]
fn malformed_json_and_missing_bodies_use_the_error_envelope() {
    let (_home, handle, token) = start_api();

    for (path, content_type, body) in [
        ("/api/v1/items", Some("application/json"), "{"),
        ("/api/v1/items", Some("application/json"), ""),
        ("/api/v1/items", None, ""),
        ("/api/v1/sections", Some("application/json"), "{\"name\":"),
    ] {
        let response = authorized_post_raw(&handle, &token, path, content_type, body);
        assert_eq!(
            response.status(),
            400,
            "body rejection must be a 400 for {path} {content_type:?} {body:?}"
        );
        let error = read_json(response);
        let keys: BTreeSet<&str> = error
            .as_object()
            .expect("error envelope")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(["error"]));
        assert_eq!(error_code(&error), "invalid_json");
        assert!(error["error"]["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()));
    }
}

#[test]
fn unknown_enum_values_are_400_envelope_errors() {
    let (_home, handle, token) = start_api();

    let medium = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/unknown-medium",
            "title": "Unknown medium",
            "medium": "radio",
        }),
    );
    assert_eq!(medium.status(), 400);
    assert_eq!(error_code(&read_json(medium)), "invalid_json");

    let kind = authorized_post_json(
        &handle,
        &token,
        "/api/v1/sections",
        &serde_json::json!({ "name": "Weekly", "kind": "weekly" }),
    );
    assert_eq!(kind.status(), 400);
    assert_eq!(error_code(&read_json(kind)), "invalid_json");
}

#[test]
fn invalid_query_values_are_400_invalid_query_errors() {
    let (_home, handle, token) = start_api();

    let limit = authorized_get(&handle, &token, "/api/v1/items?limit=abc");
    assert_eq!(limit.status(), 400);
    assert_eq!(error_code(&read_json(limit)), "invalid_query");

    let force = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items?force=maybe",
        &serde_json::json!({
            "url": "https://example.com/force-maybe",
            "title": "Force",
        }),
    );
    assert_eq!(force.status(), 400);
    assert_eq!(error_code(&read_json(force)), "invalid_query");
}

#[test]
fn content_round_trips_and_missing_content_is_404() {
    let (home, handle, token) = start_api();
    let (status, item) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({
            "url": "https://example.com/content",
            "title": "Content",
        }),
    );
    assert_eq!(status, 201);
    let id = item_id_of(&item);

    let missing = authorized_get(&handle, &token, &format!("/api/v1/items/{id}/content"));
    assert_eq!(missing.status(), 404);
    assert_eq!(error_code(&read_json(missing)), "not_found");

    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store
        .put_content(
            id,
            &Content {
                html: "<p>Hello world</p>".to_string(),
                text: "Hello world".to_string(),
                word_count: 2,
            },
        )
        .expect("content");

    let response = authorized_get(&handle, &token, &format!("/api/v1/items/{id}/content"));
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    let keys: BTreeSet<&str> = body
        .as_object()
        .expect("content object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["html", "text", "word_count"]));
    assert_eq!(body["html"], "<p>Hello world</p>");
    assert_eq!(body["text"], "Hello world");
    assert_eq!(body["word_count"], 2);
}

#[test]
fn unknown_and_ambiguous_item_ids_map_to_the_contract_errors() {
    let (home, handle, token) = start_api();
    let unknown = ItemId::new();

    let missing = authorized_get(&handle, &token, &format!("/api/v1/items/{unknown}"));
    assert_eq!(missing.status(), 404);
    assert_eq!(error_code(&read_json(missing)), "not_found");

    let malformed = authorized_get(&handle, &token, "/api/v1/items/not-a-uuid");
    assert_eq!(malformed.status(), 404);
    assert_eq!(error_code(&read_json(malformed)), "invalid_item_id");

    let missing_content =
        authorized_get(&handle, &token, &format!("/api/v1/items/{unknown}/content"));
    assert_eq!(missing_content.status(), 404);

    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    let now = SystemClock.now();
    let first: ItemId = "11111111-1111-4111-8111-000000000001".parse().expect("id");
    let second: ItemId = "11111111-1111-4111-8111-000000000002".parse().expect("id");
    for (id, title) in [(first, "First"), (second, "Second")] {
        let item = Item::new(
            id,
            NewItem {
                url: None,
                title: title.to_string(),
                medium: Medium::Book,
                section_id: None,
                est_minutes: None,
            },
            now,
        )
        .expect("item");
        store.insert_item(&item).expect("insert");
    }

    let ambiguous = authorized_get(&handle, &token, "/api/v1/items/11111111");
    assert_eq!(ambiguous.status(), 400);
    assert_eq!(error_code(&read_json(ambiguous)), "ambiguous_item_id");

    let exact = authorized_get(&handle, &token, &format!("/api/v1/items/{first}"));
    assert_eq!(exact.status(), 200);
    assert_eq!(item_id_of(&read_json(exact)), first);

    let prefix = authorized_get(
        &handle,
        &token,
        "/api/v1/items/11111111-1111-4111-8111-000000000002",
    );
    assert_eq!(prefix.status(), 200);
    assert_eq!(item_id_of(&read_json(prefix)), second);
}

#[test]
fn patch_updates_metadata_partially_and_clears_nullable_fields() {
    let (_home, handle, token) = start_api();
    let item = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/patch-metadata",
            "title": "Original title",
            "section_name": "Patch Lane",
        }),
    );
    let id = item_id_of(&item);
    let path = format!("/api/v1/items/{id}");

    let response = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({
            "title": "  Better title  ",
            "priority": 3.5,
            "est_minutes": 12,
            "notes": "first note",
        }),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(item_id_of(&body), id);
    assert_eq!(body["title"], "Better title");
    assert_eq!(body["priority"], 3.5);
    assert_eq!(body["est_minutes"], 12);
    assert_eq!(body["notes"], "first note");
    // PATCH must never change the lifecycle or snooze fields.
    assert_eq!(body["state"], "queued");
    assert!(body["snoozed_until"].is_null());

    // Absent fields are unchanged.
    let response = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "priority": 4.25 }),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(body["title"], "Better title");
    assert_eq!(body["priority"], 4.25);
    assert_eq!(body["est_minutes"], 12);
    assert_eq!(body["notes"], "first note");
    assert_eq!(body["state"], "queued");

    // Explicit null clears only the nullable columns.
    let response = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "est_minutes": null, "notes": null }),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert!(body["est_minutes"].is_null());
    assert!(body["notes"].is_null());
    assert_eq!(body["title"], "Better title");
    assert_eq!(body["priority"], 4.25);

    let fetched = read_json(authorized_get(&handle, &token, &path));
    assert!(fetched["est_minutes"].is_null());
    assert!(fetched["notes"].is_null());
    assert_eq!(fetched["title"], "Better title");
}

#[test]
fn patch_rejects_invalid_fields_and_accepts_a_prefix_id() {
    let (_home, handle, token) = start_api();
    let item = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/patch-invalid",
            "title": "Invalid patch target",
        }),
    );
    let id = item_id_of(&item);
    let path = format!("/api/v1/items/{id}");

    let blank = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "title": "   " }),
    );
    assert_eq!(blank.status(), 400);
    assert_eq!(error_code(&read_json(blank)), "invalid_title");

    let null_title = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "title": null }),
    );
    assert_eq!(null_title.status(), 400);
    assert_eq!(error_code(&read_json(null_title)), "invalid_title");

    // `null` is documented only for est_minutes/notes; priority null is invalid.
    let null_priority = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "priority": null }),
    );
    assert_eq!(null_priority.status(), 400);
    assert_eq!(error_code(&read_json(null_priority)), "invalid_priority");

    // serde_json rejects an overflowing float literal before the handler sees
    // it; either way a non-finite priority is a 400, never a write.
    let huge_priority = authorized_patch_raw(&handle, &token, &path, r#"{"priority":1e999}"#);
    assert_eq!(huge_priority.status(), 400);
    let huge_body = read_json(huge_priority);
    assert!(matches!(
        error_code(&huge_body),
        "invalid_json" | "invalid_priority"
    ));

    let state = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "state": "done" }),
    );
    assert_eq!(state.status(), 400);
    assert_eq!(error_code(&read_json(state)), "invalid_json");

    let snooze = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "snoozed_until": "2030-01-01T00:00:00Z" }),
    );
    assert_eq!(snooze.status(), 400);
    assert_eq!(error_code(&read_json(snooze)), "invalid_json");

    let unknown = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{}", ItemId::new()),
        &serde_json::json!({ "title": "Nobody" }),
    );
    assert_eq!(unknown.status(), 404);
    assert_eq!(error_code(&read_json(unknown)), "not_found");

    let prefix = format!("/api/v1/items/{}", &id.to_string()[..8]);
    let response = authorized_patch_json(
        &handle,
        &token,
        &prefix,
        &serde_json::json!({ "title": "Patched by prefix" }),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(item_id_of(&body), id);
    assert_eq!(body["title"], "Patched by prefix");
}

#[test]
fn patch_preserves_concurrent_edits_and_a_newer_timestamp() {
    let (home, handle, token) = start_api();
    let item = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/patch-concurrent",
            "title": "Concurrent target",
            "section_name": "Concurrent Lane",
        }),
    );
    let id = item_id_of(&item);

    // A second handle completes the item with a future instant while the API
    // still holds its own store handle. The metadata patch must not restore the
    // old state or move `updated_at` backwards.
    let future = SystemClock.now() + time::Duration::hours(1);
    let second = Store::open(&home.path().join("lestuds.db")).expect("second store");
    second.complete_item(id, future).expect("complete");

    let response = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{id}"),
        &serde_json::json!({ "title": "Concurrent patch", "notes": "patched" }),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(body["title"], "Concurrent patch");
    assert_eq!(body["notes"], "patched");
    assert_eq!(body["state"], "done");
    assert_eq!(parse_timestamp(&body["finished_at"]), future);
    assert!(parse_timestamp(&body["updated_at"]) >= future);
}

#[test]
fn patch_syncs_the_full_text_title() {
    let (_home, handle, token) = start_api();
    let item = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/patch-fts",
            "title": "Quokkaoriginal marker",
        }),
    );
    let id = item_id_of(&item);

    let response = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{id}"),
        &serde_json::json!({ "title": "Pangolinreplacement marker" }),
    );
    assert_eq!(response.status(), 200);

    let new_hits = read_json(authorized_get(
        &handle,
        &token,
        "/api/v1/items?q=Pangolinreplacement",
    ));
    let hits = new_hits["items"].as_array().expect("hits array");
    assert_eq!(hits.len(), 1, "the new title must be searchable");
    assert_eq!(item_id_of(&hits[0]["item"]), id);

    let old_hits = read_json(authorized_get(
        &handle,
        &token,
        "/api/v1/items?q=Quokkaoriginal",
    ));
    assert!(
        old_hits["items"].as_array().expect("hits array").is_empty(),
        "the old title must no longer match"
    );
}

#[test]
fn empty_patch_is_a_read_only_no_op_without_an_event() {
    let (_home, handle, token) = start_api();
    let item = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/patch-empty",
            "title": "Empty patch target",
            "section_name": "Empty Lane",
            "est_minutes": 10,
        }),
    );
    let id = item_id_of(&item);
    let path = format!("/api/v1/items/{id}");

    // Make a real edit before subscribing so the baseline is non-default.
    let setup = authorized_patch_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "notes": "keep me" }),
    );
    assert_eq!(setup.status(), 200);
    let baseline = read_json(authorized_get(&handle, &token, &path));

    let mut events = handle.events.subscribe();
    let response = authorized_patch_json(&handle, &token, &path, &serde_json::json!({}));
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(body, baseline, "an empty PATCH must not change the row");
    assert_no_event(&mut events);
}

#[test]
fn triage_files_by_name_and_id_at_the_end_of_their_estimate_group() {
    let (home, handle, token) = start_api();
    let first = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-lane-head",
            "title": "Lane head",
            "section_name": "Study Lane",
            "est_minutes": 10,
        }),
    );
    let lane = first["section_id"].clone();

    // By name: an inbox item with an estimate lands at the end of the estimated
    // group, behind the seeded estimated item.
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-by-name",
            "title": "Triage by name",
        }),
    );
    let inbox_id = item_id_of(&inbox);
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/triage"),
        &serde_json::json!({ "section_name": "Study Lane", "est_minutes": 25 }),
    );
    assert_eq!(response.status(), 200);
    let triaged = read_json(response);
    assert_eq!(triaged["state"], "queued");
    assert_eq!(triaged["section_id"], lane);
    assert_eq!(triaged["est_minutes"], 25);
    assert!(
        triaged["priority"].as_f64().expect("priority")
            > first["priority"].as_f64().expect("priority"),
        "an estimated triage appends behind the estimated group tail"
    );

    let section_id: SectionId = lane.as_str().expect("section id").parse().expect("uuid");
    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    let lane_items = store.lane_items(section_id).expect("lane items");
    assert_eq!(
        lane_items.last().map(|item| item.id),
        Some(inbox_id),
        "the triaged item is last in lane order"
    );

    // By id: seed existing queued work, then triage behind it.
    let section = create_section(&handle, &token, "Id Lane", None);
    let section_id = section_id_of(&section);
    let seeded = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-id-head",
            "title": "Id lane head",
            "section_id": section_id.to_string(),
            "est_minutes": 10,
        }),
    );
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-by-id",
            "title": "Triage by id",
        }),
    );
    let inbox_id = item_id_of(&inbox);
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/triage"),
        &serde_json::json!({ "section_id": section_id.to_string() }),
    );
    assert_eq!(response.status(), 200);
    let triaged = read_json(response);
    assert_eq!(triaged["section_id"], section_id.to_string());
    assert_eq!(triaged["state"], "queued");
    // The seeded item is estimated and this one is not, so they sit in
    // different display groups; only the lane order below is meaningful.
    let id_lane_items = store.lane_items(section_id).expect("id lane items");
    assert_eq!(
        id_lane_items.first().map(|item| item.id),
        Some(item_id_of(&seeded)),
        "the estimated seed leads the id lane"
    );
    assert_eq!(
        id_lane_items.last().map(|item| item.id),
        Some(inbox_id),
        "the triaged item is last in the id lane"
    );
}

#[test]
fn triage_updates_the_last_used_section_default() {
    let (home, handle, token) = start_api();
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-default",
            "title": "Triage default",
        }),
    );
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{}/triage", item_id_of(&inbox)),
        &serde_json::json!({ "section_name": "Remembered Lane" }),
    );
    assert_eq!(response.status(), 200);
    let triaged = read_json(response);
    let section = triaged["section"]["id"]
        .as_str()
        .expect("section id")
        .parse::<SectionId>()
        .expect("section uuid");

    let stored = Config::load(home.path()).expect("reload config");
    assert_eq!(
        stored.default_section_id,
        Some(section),
        "a successful triage becomes the last-used lane"
    );
}

#[test]
fn triage_rejects_non_inbox_items_and_invalid_selectors() {
    let (_home, handle, token) = start_api();
    let queued = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-non-inbox",
            "title": "Already filed",
            "section_name": "Study Lane",
        }),
    );
    let queued_id = item_id_of(&queued);
    let section = create_section(&handle, &token, "Id Lane", None);
    let section_id = section_id_of(&section);

    let non_inbox = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}/triage"),
        &serde_json::json!({ "section_name": "Study Lane" }),
    );
    assert_eq!(non_inbox.status(), 409);
    assert_eq!(error_code(&read_json(non_inbox)), "conflict");

    // Exactly one selector is required.
    let neither = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}/triage"),
        &serde_json::json!({ "est_minutes": 5 }),
    );
    assert_eq!(neither.status(), 400);
    assert_eq!(error_code(&read_json(neither)), "invalid_section");

    let both = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}/triage"),
        &serde_json::json!({
            "section_id": section_id.to_string(),
            "section_name": "Study Lane",
        }),
    );
    assert_eq!(both.status(), 400);
    assert_eq!(error_code(&read_json(both)), "invalid_section");

    let unknown_item = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{}/triage", ItemId::new()),
        &serde_json::json!({ "section_name": "Study Lane" }),
    );
    assert_eq!(unknown_item.status(), 404);
    assert_eq!(error_code(&read_json(unknown_item)), "not_found");

    // A valid item plus an unknown section must fail on the section specifically.
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/triage-unknown-section",
            "title": "Valid inbox item",
        }),
    );
    let inbox_id = item_id_of(&inbox);
    let unknown_section = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/triage"),
        &serde_json::json!({ "section_id": SectionId::new().to_string() }),
    );
    assert_eq!(unknown_section.status(), 404);
    let unknown_section_body = read_json(unknown_section);
    assert_eq!(error_code(&unknown_section_body), "not_found");
    assert_eq!(
        unknown_section_body
            .pointer("/error/message")
            .and_then(serde_json::Value::as_str),
        Some("section not found")
    );
}

#[test]
fn complete_marks_an_item_done_and_rejects_inbox_items() {
    let (_home, handle, token) = start_api();
    let queued = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/complete-queued",
            "title": "Complete me",
            "section_name": "Complete Lane",
        }),
    );
    let id = item_id_of(&queued);

    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{id}/complete"),
        &serde_json::json!({}),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(body["state"], "done");
    assert!(!body["finished_at"].is_null());

    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/complete-inbox",
            "title": "Inbox item",
        }),
    );
    let inbox_id = item_id_of(&inbox);
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/complete"),
        &serde_json::json!({}),
    );
    assert_eq!(response.status(), 409);
    assert_eq!(error_code(&read_json(response)), "conflict");

    let unknown = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{}/complete", ItemId::new()),
        &serde_json::json!({}),
    );
    assert_eq!(unknown.status(), 404);
    assert_eq!(error_code(&read_json(unknown)), "not_found");

    let malformed = authorized_post_json(
        &handle,
        &token,
        "/api/v1/items/not-a-uuid/complete",
        &serde_json::json!({}),
    );
    assert_eq!(malformed.status(), 404);
    assert_eq!(error_code(&read_json(malformed)), "invalid_item_id");
}

#[test]
fn snooze_accepts_the_boundary_as_given() {
    let (_home, handle, token) = start_api();
    let queued = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/snooze-queued",
            "title": "Snooze me",
            "section_name": "Snooze Lane",
        }),
    );
    let id = item_id_of(&queued);

    // A past instant is stored exactly as supplied: the API adds no future-only
    // validation of its own.
    let past = SystemClock.now() - time::Duration::hours(1);
    let until = past.format(&Rfc3339).expect("format until");
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{id}/snooze"),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(response.status(), 200);
    let body = read_json(response);
    assert_eq!(parse_timestamp(&body["snoozed_until"]), past);
    assert_eq!(body["state"], "queued");
}

#[test]
fn snooze_rejects_inbox_done_and_archived_items() {
    let (home, handle, token) = start_api();
    let until = (SystemClock.now() + time::Duration::hours(2))
        .format(&Rfc3339)
        .expect("format until");

    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/snooze-inbox",
            "title": "Inbox snooze",
        }),
    );
    let inbox_id = item_id_of(&inbox);
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/snooze"),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(response.status(), 409);
    assert_eq!(error_code(&read_json(response)), "snooze_not_allowed");

    let done = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/snooze-done",
            "title": "Done snooze",
            "section_name": "Snooze Lane",
        }),
    );
    let done_id = item_id_of(&done);
    let completed = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{done_id}/complete"),
        &serde_json::json!({}),
    );
    assert_eq!(completed.status(), 200);
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{done_id}/snooze"),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(response.status(), 409);
    assert_eq!(error_code(&read_json(response)), "snooze_not_allowed");

    let archived = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/snooze-archived",
            "title": "Archived snooze",
            "section_name": "Snooze Lane",
        }),
    );
    let archived_id = item_id_of(&archived);
    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    let mut stored = store.get_item(archived_id).expect("get").expect("item");
    stored.state = ItemState::Archived;
    store.update_item(&stored).expect("archive");
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{archived_id}/snooze"),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(response.status(), 409);
    assert_eq!(error_code(&read_json(response)), "snooze_not_allowed");

    let invalid = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/snooze"),
        &serde_json::json!({ "until": "tomorrow" }),
    );
    assert_eq!(invalid.status(), 400);
    assert_eq!(error_code(&read_json(invalid)), "invalid_until");

    let unknown = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{}/snooze", ItemId::new()),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(unknown.status(), 404);
}

#[test]
fn progress_validates_and_persists_for_reading_items() {
    let (home, handle, token) = start_api();
    let queued = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/progress-reading",
            "title": "Progress item",
            "section_name": "Progress Lane",
        }),
    );
    let id = item_id_of(&queued);
    let path = format!("/api/v1/items/{id}/progress");

    let not_reading = authorized_post_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "fraction": 0.5 }),
    );
    assert_eq!(not_reading.status(), 409);
    assert_eq!(error_code(&read_json(not_reading)), "progress_not_allowed");

    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.open_item(id, SystemClock.now()).expect("open");

    let response = authorized_post_json(
        &handle,
        &token,
        &path,
        &serde_json::json!({ "fraction": 0.5 }),
    );
    assert_eq!(response.status(), 200);
    assert_eq!(read_json(response)["progress"], 0.5);

    // Finite out-of-range values are rejected at the HTTP boundary; clamping
    // remains a store-internal affordance for non-HTTP callers.
    for fraction in [1.4, -0.2] {
        let response = authorized_post_json(
            &handle,
            &token,
            &path,
            &serde_json::json!({ "fraction": fraction }),
        );
        assert_eq!(response.status(), 400, "fraction {fraction}");
        assert_eq!(error_code(&read_json(response)), "invalid_progress");
    }
    // The rejected writes left the accepted value untouched.
    let fetched = read_json(authorized_get(
        &handle,
        &token,
        &format!("/api/v1/items/{id}"),
    ));
    assert_eq!(fetched["progress"], 0.5);

    // Both inclusive boundaries are accepted.
    for (fraction, expected) in [(0.0, 0.0), (1.0, 1.0)] {
        let response = authorized_post_json(
            &handle,
            &token,
            &path,
            &serde_json::json!({ "fraction": fraction }),
        );
        assert_eq!(response.status(), 200, "fraction {fraction}");
        assert_eq!(read_json(response)["progress"], expected);
    }

    let huge = authorized_post_raw(
        &handle,
        &token,
        &path,
        Some("application/json"),
        r#"{"fraction":1e999}"#,
    );
    assert_eq!(huge.status(), 400);
    let huge_body = read_json(huge);
    assert!(matches!(
        error_code(&huge_body),
        "invalid_json" | "invalid_progress"
    ));

    let unknown = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{}/progress", ItemId::new()),
        &serde_json::json!({ "fraction": 0.5 }),
    );
    assert_eq!(unknown.status(), 404);
}

#[test]
fn successful_actions_emit_change_events() {
    let (home, handle, token) = start_api();
    let queued = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/events-queued",
            "title": "Event queued",
            "section_name": "Event Lane",
        }),
    );
    let queued_id = item_id_of(&queued);
    let event_section: SectionId = queued["section_id"]
        .as_str()
        .expect("event section")
        .parse()
        .expect("section uuid");
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/events-inbox",
            "title": "Event inbox",
        }),
    );
    let inbox_id = item_id_of(&inbox);
    let mut events = handle.events.subscribe();

    let patched = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}"),
        &serde_json::json!({ "title": "Event queued patched" }),
    );
    assert_eq!(patched.status(), 200);
    assert_event(&mut events, ChangeKind::MetadataUpdated, queued_id);

    let triaged = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/triage"),
        &serde_json::json!({ "section_name": "Event Lane" }),
    );
    assert_eq!(triaged.status(), 200);
    let triaged_event = assert_event(&mut events, ChangeKind::Triaged, inbox_id);
    assert_eq!(
        triaged_event.section_id,
        Some(event_section),
        "a Triage event names the destination section"
    );

    let completed = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/complete"),
        &serde_json::json!({}),
    );
    assert_eq!(completed.status(), 200);
    assert_event(&mut events, ChangeKind::Completed, inbox_id);

    let until = (SystemClock.now() + time::Duration::hours(2))
        .format(&Rfc3339)
        .expect("format until");
    let snoozed = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}/snooze"),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(snoozed.status(), 200);
    assert_event(&mut events, ChangeKind::Snoozed, queued_id);

    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store
        .open_item(queued_id, SystemClock.now())
        .expect("open item");
    let progressed = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}/progress"),
        &serde_json::json!({ "fraction": 0.25 }),
    );
    assert_eq!(progressed.status(), 200);
    assert_event(&mut events, ChangeKind::Progressed, queued_id);
}

#[test]
fn failed_actions_do_not_emit_change_events() {
    let (home, handle, token) = start_api();
    let queued = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/events-queued-failure",
            "title": "Queued failure",
            "section_name": "Failure Lane",
        }),
    );
    let queued_id = item_id_of(&queued);
    let reading = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/events-reading-failure",
            "title": "Reading failure",
            "section_name": "Failure Lane",
        }),
    );
    let reading_id = item_id_of(&reading);
    let done = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/events-done-failure",
            "title": "Done failure",
            "section_name": "Failure Lane",
        }),
    );
    let done_id = item_id_of(&done);
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/events-inbox-failure",
            "title": "Inbox failure",
        }),
    );
    let inbox_id = item_id_of(&inbox);

    let now = SystemClock.now();
    let store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.open_item(reading_id, now).expect("open reading item");
    store
        .complete_item(done_id, now)
        .expect("complete done item");
    let until = (now + time::Duration::hours(2))
        .format(&Rfc3339)
        .expect("format until");
    let mut events = handle.events.subscribe();

    let rejected_triage = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{reading_id}/triage"),
        &serde_json::json!({ "section_name": "Failure Lane" }),
    );
    assert_eq!(rejected_triage.status(), 409);
    assert_no_event(&mut events);

    let rejected_snooze = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{done_id}/snooze"),
        &serde_json::json!({ "until": until }),
    );
    assert_eq!(rejected_snooze.status(), 409);
    assert_no_event(&mut events);

    let rejected_complete = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox_id}/complete"),
        &serde_json::json!({}),
    );
    assert_eq!(rejected_complete.status(), 409);
    assert_no_event(&mut events);

    let rejected_progress = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}/progress"),
        &serde_json::json!({ "fraction": 0.5 }),
    );
    assert_eq!(rejected_progress.status(), 409);
    assert_no_event(&mut events);

    let rejected_patch = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{queued_id}"),
        &serde_json::json!({ "priority": null }),
    );
    assert_eq!(rejected_patch.status(), 400);
    assert_no_event(&mut events);
}

// ---- POST /api/v1/captures/{id}/undo ----

fn undo(handle: &ApiHandle, token: &str, id: &str) -> (u16, serde_json::Value) {
    capture_item(
        handle,
        token,
        &format!("/api/v1/captures/{id}/undo"),
        &serde_json::json!({}),
    )
}

fn item_status(handle: &ApiHandle, token: &str, id: &str) -> u16 {
    agent()
        .get(format!("{}/api/v1/items/{id}", base(handle)))
        .header("Authorization", bearer(token))
        .call()
        .expect("get item")
        .status()
        .as_u16()
}

fn assert_refused(handle: &ApiHandle, token: &str, id: &str) {
    let (status, body) = undo(handle, token, id);
    assert_eq!(status, 409, "{body}");
    assert_eq!(error_code(&body), "undo_unavailable");
    assert_eq!(item_status(handle, token, id), 200, "item must survive");
}

#[test]
fn undo_deletes_a_fresh_inbox_capture_and_announces_it() {
    let (_home, handle, token) = start_api();
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/undo-me", "title": "Undo me" }),
    );
    let id = captured["id"].as_str().unwrap().to_string();
    let mut events = handle.events.subscribe();

    let (status, body) = undo(&handle, &token, &id);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["deleted"], id);
    assert_eq!(item_status(&handle, &token, &id), 404);
    assert_event(&mut events, ChangeKind::Deleted, item_id_of(&captured));

    // The URL is free again, and a second undo has nothing to act on.
    let (status, _) = undo(&handle, &token, &id);
    assert_eq!(status, 409);
    capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/undo-me" }),
    );
}

#[test]
fn undo_deletes_a_capture_that_was_auto_filed() {
    let (_home, handle, token) = start_api();
    let lane = create_section(&handle, &token, "Reading", None);
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/filed",
            "section_id": lane["id"],
        }),
    );
    assert_eq!(captured["state"], "queued");
    let id = captured["id"].as_str().unwrap();
    assert_eq!(undo(&handle, &token, id).0, 200);
    assert_eq!(item_status(&handle, &token, id), 404);
}

#[test]
fn undo_refuses_a_save_that_matched_an_existing_item() {
    let (home, handle, token) = start_api();
    // An item that already existed, so the capture below matches it.
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let existing = ItemId::new();
    let item = Item::new(
        existing,
        NewItem {
            url: Some("https://example.com/already".to_string()),
            title: "Already".to_string(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        SystemClock.now(),
    )
    .unwrap();
    store.insert_capture(&item, false).unwrap();

    let (status, _) = capture_item(
        &handle,
        &token,
        "/api/v1/items",
        &serde_json::json!({ "url": "https://example.com/already" }),
    );
    assert_eq!(status, 409, "plain duplicate");
    assert_refused(&handle, &token, &existing.to_string());

    let (status, forced) = capture_item(
        &handle,
        &token,
        "/api/v1/items?force=true",
        &serde_json::json!({ "url": "https://example.com/already" }),
    );
    assert_eq!(status, 200, "forced duplicate returns the existing item");
    assert_eq!(item_id_of(&forced), existing);
    assert_refused(&handle, &token, &existing.to_string());
}

#[test]
fn undo_refuses_items_the_capture_route_did_not_create() {
    let (home, handle, token) = start_api();
    // Made behind the API's back, as the CLI or the app would.
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let id = ItemId::new();
    let now = SystemClock.now();
    let item = Item::new(
        id,
        NewItem {
            url: Some("https://example.com/elsewhere".to_string()),
            title: "Elsewhere".to_string(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .unwrap();
    store.insert_capture(&item, false).unwrap();
    assert_refused(&handle, &token, &id.to_string());

    // An id that never existed is the same refusal, not a probe for existence.
    let (status, body) = undo(&handle, &token, &ItemId::new().to_string());
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "undo_unavailable");

    let (status, body) = undo(&handle, &token, "not-a-uuid");
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_item_id");
}

#[test]
fn undo_refuses_an_item_that_was_used_or_edited_since() {
    let (home, handle, token) = start_api();
    let lane = create_section(&handle, &token, "Reading", None);
    let capture = |name: &str| {
        let item = capture_with(
            &handle,
            &token,
            &serde_json::json!({
                "url": format!("https://example.com/{name}"),
                "section_id": lane["id"],
            }),
        );
        item["id"].as_str().unwrap().to_string()
    };

    let opened = capture("opened");
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    store
        .open_item(opened.parse().unwrap(), SystemClock.now())
        .unwrap();
    assert_refused(&handle, &token, &opened);

    let noted = capture("noted");
    let response = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{noted}"),
        &serde_json::json!({ "notes": "keep this" }),
    );
    assert_eq!(response.status(), 200);
    assert_refused(&handle, &token, &noted);

    let reprioritised = capture("priority");
    let response = authorized_patch_json(
        &handle,
        &token,
        &format!("/api/v1/items/{reprioritised}"),
        &serde_json::json!({ "priority": 2.5 }),
    );
    assert_eq!(response.status(), 200);
    assert_refused(&handle, &token, &reprioritised);

    let snoozed = capture("snoozed");
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{snoozed}/snooze"),
        &serde_json::json!({ "until": "2999-01-01T00:00:00Z" }),
    );
    assert_eq!(response.status(), 200);
    assert_refused(&handle, &token, &snoozed);

    let done = capture("done");
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{done}/complete"),
        &serde_json::json!({}),
    );
    assert_eq!(response.status(), 200);
    assert_refused(&handle, &token, &done);

    // Filed out of the inbox since the capture.
    let inbox = capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/inbox" }),
    );
    let inbox = inbox["id"].as_str().unwrap().to_string();
    let response = authorized_post_json(
        &handle,
        &token,
        &format!("/api/v1/items/{inbox}/triage"),
        &serde_json::json!({ "section_name": "Elsewhere lane" }),
    );
    assert_eq!(response.status(), 200);
    assert_refused(&handle, &token, &inbox);
}

#[test]
fn undo_after_the_item_was_deleted_in_the_app_is_the_uniform_refusal() {
    let (home, handle, token) = start_api();
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/gone" }),
    );
    let id = captured["id"].as_str().unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    store.delete_item(item_id_of(&captured)).unwrap();

    let (status, body) = undo(&handle, &token, id);
    assert_eq!(status, 409, "{body}");
    assert_eq!(error_code(&body), "undo_unavailable");
}

#[test]
fn undo_refuses_an_edited_title_or_estimate_but_not_extraction() {
    let (home, handle, token) = start_api();
    let capture = |name: &str| {
        let item = capture_with(
            &handle,
            &token,
            &serde_json::json!({ "url": format!("https://example.com/{name}") }),
        );
        item["id"].as_str().unwrap().to_string()
    };
    let patch = |id: &str, body: serde_json::Value| {
        let response =
            authorized_patch_json(&handle, &token, &format!("/api/v1/items/{id}"), &body);
        assert_eq!(response.status(), 200);
    };

    let titled = capture("titled");
    patch(&titled, serde_json::json!({ "title": "My own title" }));
    assert_refused(&handle, &token, &titled);

    let estimated = capture("estimated");
    patch(&estimated, serde_json::json!({ "est_minutes": 42 }));
    assert_refused(&handle, &token, &estimated);

    // Background extraction rewrites the placeholder title and fills the estimate.
    let extracted = capture("extracted");
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let wanted: ItemId = extracted.parse().unwrap();
    let job = loop {
        let job = store
            .claim_job(SystemClock.now())
            .unwrap()
            .expect("extraction job");
        if job.item_id == Some(wanted) {
            break job;
        }
    };
    store
        .finish_extraction(
            job.id,
            wanted,
            &lestuds_store::ExtractionWrite {
                source_url: "https://example.com/extracted".to_string(),
                content: Content {
                    html: "<p>x</p>".to_string(),
                    text: "x".to_string(),
                    word_count: 1,
                },
                title: "From the page".to_string(),
                byline: None,
                site: None,
                est_minutes: 6,
            },
            SystemClock.now(),
        )
        .unwrap();
    let after = store.get_item(extracted.parse().unwrap()).unwrap().unwrap();
    assert_eq!(after.title, "From the page");
    let (status, body) = undo(&handle, &token, &extracted);
    assert_eq!(status, 200, "{body}");
}

#[test]
fn undo_keeps_the_section_the_capture_created_and_restores_the_default_lane() {
    let (home, handle, token) = start_api();
    let before = Config::load(home.path()).unwrap().default_section_id;
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/new-lane",
            "section_name": "Brand new lane",
        }),
    );
    let lane = captured["section_id"].as_str().unwrap().to_string();
    assert_eq!(
        Config::load(home.path()).unwrap().default_section_id,
        Some(lane.parse().unwrap())
    );
    let id = captured["id"].as_str().unwrap();
    assert_eq!(undo(&handle, &token, id).0, 200);
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    assert!(
        store.get_section(lane.parse().unwrap()).unwrap().is_some(),
        "undo never deletes a lane"
    );
    assert_eq!(
        Config::load(home.path()).unwrap().default_section_id,
        before
    );
}

#[test]
fn undo_keeps_the_default_lane_when_a_later_capture_filed_into_it() {
    let (home, handle, token) = start_api();
    let first = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/first",
            "section_name": "Shared lane",
        }),
    );
    let lane = first["section_id"].clone();
    capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/second",
            "section_id": lane,
        }),
    );
    assert_eq!(undo(&handle, &token, first["id"].as_str().unwrap()).0, 200);
    assert_eq!(
        Config::load(home.path()).unwrap().default_section_id,
        Some(lane.as_str().unwrap().parse().unwrap()),
        "a newer capture relies on the default"
    );
}

#[test]
fn undo_after_a_delete_and_restore_through_another_store_is_refused() {
    let (home, handle, token) = start_api();
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/restored" }),
    );
    let id = captured["id"].as_str().unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let snapshot = store.delete_item_snapshot(item_id_of(&captured)).unwrap();
    store.restore_item(&snapshot).unwrap();

    let (status, body) = undo(&handle, &token, id);
    assert_eq!(status, 409, "{body}");
    assert_eq!(error_code(&body), "undo_unavailable");
    assert!(store.get_item(item_id_of(&captured)).unwrap().is_some());
}

#[test]
fn undo_keeps_an_existing_section_and_a_default_lane_the_user_changed() {
    let (home, handle, token) = start_api();
    let existing = create_section(&handle, &token, "Existing", None);
    let other = create_section(&handle, &token, "Other", None);
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/old-lane",
            "section_id": existing["id"],
        }),
    );
    // A later save into another lane makes that lane the remembered default.
    let other_id: SectionId = other["id"].as_str().unwrap().parse().unwrap();
    capture_with(
        &handle,
        &token,
        &serde_json::json!({
            "url": "https://example.com/other-lane",
            "section_id": other["id"],
        }),
    );
    assert_eq!(
        undo(&handle, &token, captured["id"].as_str().unwrap()).0,
        200
    );
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    assert!(store
        .get_section(existing["id"].as_str().unwrap().parse().unwrap())
        .unwrap()
        .is_some());
    assert_eq!(
        Config::load(home.path()).unwrap().default_section_id,
        Some(other_id),
        "a default the user moved on to is not reset"
    );
}

#[test]
fn undo_refuses_a_capture_older_than_two_minutes() {
    let (home, handle, token) = start_api();
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/old" }),
    );
    let id = captured["id"].as_str().unwrap();
    let old = (SystemClock.now() - time::Duration::minutes(3))
        .format(&Rfc3339)
        .unwrap();
    rusqlite::Connection::open(home.path().join("lestuds.db"))
        .unwrap()
        .execute("UPDATE items SET added_at = ?1", [old])
        .unwrap();
    assert_refused(&handle, &token, id);
}

#[test]
fn undo_keeps_the_same_auth_and_origin_checks_as_other_item_routes() {
    let (_home, handle, token) = start_api();
    let captured = capture_with(
        &handle,
        &token,
        &serde_json::json!({ "url": "https://example.com/guarded" }),
    );
    let id = captured["id"].as_str().unwrap();
    let url = format!("{}/api/v1/captures/{id}/undo", base(&handle));
    let post = |origin: Option<&str>, auth: Option<String>| {
        let mut request = agent()
            .post(&url)
            .header("Content-Type", "application/json");
        if let Some(origin) = origin {
            request = request.header("Origin", origin);
        }
        if let Some(auth) = auth {
            request = request.header("Authorization", auth);
        }
        request.send("{}").expect("undo request")
    };

    assert_eq!(post(None, None).status(), 401);
    assert_eq!(post(None, Some(bearer(WRONG_TOKEN))).status(), 403);
    assert_eq!(post(Some(PAIRED_ORIGIN), None).status(), 401);
    assert_eq!(
        post(Some(PAIRED_ORIGIN), Some(bearer(WRONG_TOKEN))).status(),
        403
    );
    assert_eq!(post(Some(WEB_ORIGIN), Some(bearer(&token))).status(), 403);
    assert_eq!(
        post(Some(UNPAIRED_ORIGIN), Some(bearer(&token))).status(),
        403
    );
    assert_eq!(item_status(&handle, &token, id), 200, "nothing was deleted");

    let response = post(Some(PAIRED_ORIGIN), Some(bearer(&token)));
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some(PAIRED_ORIGIN)
    );
}

#[test]
fn a_store_write_blocked_on_sqlite_does_not_stall_other_requests() {
    let (home, handle, token) = start_api();
    // Another connection holds the write lock, so the section insert below waits
    // on SQLite's busy timeout.
    let blocker = rusqlite::Connection::open(home.path().join("lestuds.db")).expect("open db");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("take write lock");

    let url = format!("{}/api/v1/sections", base(&handle));
    let writer = std::thread::spawn(move || {
        agent()
            .post(url)
            .header("Authorization", bearer(&token))
            .header("Content-Type", "application/json")
            .send(serde_json::json!({ "name": "Blocked" }).to_string())
            .expect("blocked post")
            .status()
    });
    // Let the request reach the handler and block inside SQLite.
    std::thread::sleep(Duration::from_millis(300));

    let started = std::time::Instant::now();
    let health = agent().get(health_url(&handle)).call().expect("health");
    assert_eq!(health.status(), 200);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "health must answer while a write waits on SQLite, took {:?}",
        started.elapsed()
    );

    blocker.execute_batch("COMMIT").expect("release lock");
    assert_eq!(writer.join().expect("writer thread"), 201);
    handle.shutdown();
}
