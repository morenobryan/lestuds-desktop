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
use std::sync::Arc;
use std::time::Duration;

use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode, ChangeEvent, ChangeKind};
use lestuds_core::ItemId;
use lestuds_store::config::{Config, Token};
use lestuds_store::Store;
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

fn api_config(home: &Path, port: u16) -> (ApiConfig, String) {
    let mut config = Config::load(home).expect("config");
    config.paired_origins.push(PAIRED_ORIGIN.to_string());
    config.save(home).expect("save config");

    let token = Token::load_or_create(home).expect("token");
    let exposed = token.expose().to_string();

    let mut store = Store::open(&home.join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let (events, _receiver) = broadcast::channel(16);

    let config = ApiConfig {
        home: home.to_path_buf(),
        store: Arc::new(store),
        port,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(config)),
        events,
        mode: ApiMode::Desktop,
    };
    (config, exposed)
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

fn base(handle: &ApiHandle) -> String {
    format!("http://{}", handle.addr)
}

fn items_url(handle: &ApiHandle) -> String {
    format!("{}/api/v1/items", base(handle))
}

fn health_url(handle: &ApiHandle) -> String {
    format!("{}/api/v1/health", base(handle))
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
    assert_eq!(response.status(), 404);
    assert_eq!(error_code(&read_json(response)), "not_found");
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

    assert_eq!(response.status(), 404);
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
fn pair_routes_are_not_mounted_yet() {
    let (_home, handle, token) = start_api();
    let response = agent()
        .post(format!("{}/api/v1/pair/requests", base(&handle)))
        .header("Origin", PAIRED_ORIGIN)
        .header("Authorization", bearer(&token))
        .send_empty()
        .expect("pair request");
    assert_eq!(response.status(), 404);
    assert_eq!(error_code(&read_json(response)), "not_found");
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
