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

use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode, ChangeEvent, ChangeKind};
use lestuds_core::{
    Clock, ExtractionStatus, Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind,
    SystemClock,
};
use lestuds_store::config::{Config, Token};
use lestuds_store::{Content, JobOutcome, Store};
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
        events,
        mode: ApiMode::Desktop,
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
        "the failed capture must not emit a change event"
    );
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
        BTreeSet::from(["id", "name", "kind", "position", "is_focus"])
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
        .expect("page object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, BTreeSet::from(["items", "next"]));
    let first = &blank["items"].as_array().expect("items")[0];
    assert!(first.get("id").is_some(), "empty q returns ordinary items");
    assert!(first.get("snippet").is_none());
}

#[test]
fn capture_persists_metadata_and_files_at_the_lane_tail() {
    let (_home, handle, token) = start_api();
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
    let first_priority = item["priority"].as_f64().expect("priority");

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
    assert!(
        second["priority"].as_f64().expect("priority") > first_priority,
        "the second capture sits after the first at the lane tail"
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
            "medium": "podcast",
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
