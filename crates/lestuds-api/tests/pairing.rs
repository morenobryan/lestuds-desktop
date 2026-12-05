//! Pairing lifecycle tests: extension-origin validation, limits, approval delivery,
//! denial, expiry, revocation, headless availability and the pair-route CORS exemption.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use lestuds_api::{
    install_config_read_hook, remove_paired_origin, start, update_config, ApiConfig, ApiHandle,
    ApiMode, ExtractionGate, PairPrompt, PairingError, PairingManager,
};
use lestuds_store::config::{Config, Token};
use lestuds_store::Store;
use time::OffsetDateTime;
use tokio::sync::{broadcast, Notify, RwLock};

const EXTENSION_A: &str = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const EXTENSION_B: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CLIENT_NAME: &str = "lestuds for Chrome";
const PAIR_REQUESTS: &str = "/api/v1/pair/requests";
const WEB_ORIGIN: &str = "https://evil.example";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into()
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

struct TestApi {
    home: tempfile::TempDir,
    handle: ApiHandle,
    token: String,
}

impl TestApi {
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

fn start_api(mode: ApiMode) -> TestApi {
    start_api_with_window(mode, None)
}

fn start_api_with_window(mode: ApiMode, window: Option<Duration>) -> TestApi {
    let home = tempfile::tempdir().expect("tempdir");
    let config = Config::load(home.path()).expect("config");
    let token = Token::load_or_create(home.path()).expect("token");
    let exposed = token.expose().to_string();

    let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let (events, _receiver) = broadcast::channel(16);
    let config = Arc::new(RwLock::new(config));
    let token = Arc::new(RwLock::new(token));
    let config_lock = Arc::new(tokio::sync::Mutex::new(()));

    let pairing = match mode {
        ApiMode::Desktop => Some(window.map_or_else(
            || {
                PairingManager::new(
                    home.path().to_path_buf(),
                    Arc::clone(&config),
                    Arc::clone(&token),
                    "http://127.0.0.1:0",
                    Arc::clone(&config_lock),
                )
            },
            |window| {
                PairingManager::with_window(
                    home.path().to_path_buf(),
                    Arc::clone(&config),
                    Arc::clone(&token),
                    "http://127.0.0.1:0",
                    Arc::clone(&config_lock),
                    window,
                )
            },
        )),
        ApiMode::Headless => None,
    };

    let handle = start(ApiConfig {
        home: home.path().to_path_buf(),
        store: Arc::new(store),
        port: 0,
        token,
        config,
        config_lock,
        events,
        extraction_gate: ExtractionGate::default(),
        extraction_trigger: Arc::new(Notify::new()),
        mode,
        pairing,
        command_timeout: lestuds_api::COMMAND_TIMEOUT,
        canonical_port: None,
    })
    .expect("start api");

    TestApi {
        home,
        handle,
        token: exposed,
    }
}

fn create_pair(handle: &ApiHandle, origin: &str, client_name: &str) -> serde_json::Value {
    let response = agent()
        .post(format!("http://{}{PAIR_REQUESTS}", handle.addr))
        .header("Origin", origin)
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": client_name }).to_string())
        .expect("pair request");
    assert_eq!(
        response.status().as_u16(),
        200,
        "create pair request status"
    );
    read_json(response)
}

/// Poll the way the extension does: Chrome omits `Origin` on an extension's GET to
/// a host it has permission for, but always sends it on POST.
fn poll_pair(handle: &ApiHandle, origin: &str, id: &str) -> ureq::http::Response<ureq::Body> {
    agent()
        .post(format!("http://{}{PAIR_REQUESTS}/{id}", handle.addr))
        .header("Origin", origin)
        .header("Content-Type", "application/json")
        .send("{}")
        .expect("pair poll")
}

fn poll_pair_get(handle: &ApiHandle, origin: &str, id: &str) -> ureq::http::Response<ureq::Body> {
    agent()
        .get(format!("http://{}{PAIR_REQUESTS}/{id}", handle.addr))
        .header("Origin", origin)
        .call()
        .expect("pair poll")
}

fn authorized_items(
    handle: &ApiHandle,
    token: &str,
    origin: &str,
) -> ureq::http::Response<ureq::Body> {
    agent()
        .get(format!("http://{}/api/v1/items", handle.addr))
        .header("Origin", origin)
        .header("Authorization", format!("Bearer {token}"))
        .call()
        .expect("authorized items")
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

fn approve(handle: &ApiHandle, id: &str) {
    block_on(
        handle
            .pairing
            .as_ref()
            .expect("pairing")
            .approve(id, OffsetDateTime::now_utc()),
    )
    .expect("approve");
}

fn deny(handle: &ApiHandle, id: &str) {
    handle
        .pairing
        .as_ref()
        .expect("pairing")
        .deny(id, OffsetDateTime::now_utc())
        .expect("deny");
}

#[test]
fn extension_origin_requests_pairing_and_polls_pending() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    assert_eq!(created["status"], "pending");
    let id = created["id"].as_str().expect("request id");

    let response = poll_pair(&api.handle, EXTENSION_A, id);
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        read_json(response),
        serde_json::json!({ "status": "pending" })
    );
}

#[test]
fn the_get_poll_still_answers_for_existing_clients() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");

    let response = poll_pair_get(&api.handle, EXTENSION_A, id);
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        read_json(response),
        serde_json::json!({ "status": "pending" })
    );
}

#[test]
fn a_poll_without_an_origin_is_rejected() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");

    let response = agent()
        .post(format!("http://{}{PAIR_REQUESTS}/{id}", api.handle.addr))
        .header("Content-Type", "application/json")
        .send("{}")
        .expect("pair poll");
    assert_eq!(response.status().as_u16(), 403);
}

#[test]
fn web_and_non_extension_origins_are_rejected_on_pair_routes() {
    let api = start_api(ApiMode::Desktop);
    let request = agent();

    for origin in [
        WEB_ORIGIN,
        "moz-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "chrome-extension://short",
        "chrome-extension://AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa0",
    ] {
        let response = request
            .post(format!("http://{}{PAIR_REQUESTS}", api.handle.addr))
            .header("Origin", origin)
            .header("Content-Type", "application/json")
            .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
            .expect("pair request");
        assert_eq!(response.status().as_u16(), 403, "origin {origin}");
        assert!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_none(),
            "rejected origin {origin} must get no CORS grant"
        );
        assert_eq!(error_code(&read_json(response)), "origin_not_allowed");
    }

    let response = request
        .post(format!("http://{}{PAIR_REQUESTS}", api.handle.addr))
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
        .expect("pair request without origin");
    assert_eq!(response.status().as_u16(), 403);
}

#[test]
fn pair_requests_require_a_json_content_type() {
    let api = start_api(ApiMode::Desktop);
    let response = agent()
        .post(format!("http://{}{PAIR_REQUESTS}", api.handle.addr))
        .header("Origin", EXTENSION_A)
        .header("Content-Type", "text/plain")
        .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
        .expect("pair request");
    assert_eq!(
        response.status().as_u16(),
        400,
        "a non-JSON pair body uses the v1 400 envelope"
    );
    assert_eq!(error_code(&read_json(response)), "invalid_json");
}

#[test]
fn pair_routes_work_without_a_bearer_token_and_without_prior_pairing() {
    let api = start_api(ApiMode::Desktop);

    let response = agent()
        .post(format!("http://{}{PAIR_REQUESTS}", api.handle.addr))
        .header("Origin", EXTENSION_A)
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
        .expect("unauthenticated pair request");
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(EXTENSION_A)
    );
    let created = read_json(response);
    let id = created["id"].as_str().expect("request id");

    let response = poll_pair(&api.handle, EXTENSION_A, id);
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(EXTENSION_A)
    );
}

#[test]
fn pair_route_preflight_is_exempt_but_normal_routes_stay_paired_only() {
    let api = start_api(ApiMode::Desktop);
    let request = agent();
    let pair_url = format!("http://{}{PAIR_REQUESTS}", api.handle.addr);
    let items_url = format!("http://{}/api/v1/items", api.handle.addr);

    let response = request
        .options(&pair_url)
        .header("Origin", EXTENSION_A)
        .header("Access-Control-Request-Method", "POST")
        .header("Access-Control-Request-Headers", "content-type")
        .call()
        .expect("pair preflight");
    assert_eq!(response.status().as_u16(), 204);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(EXTENSION_A)
    );

    let response = request
        .options(&items_url)
        .header("Origin", EXTENSION_A)
        .header("Access-Control-Request-Method", "GET")
        .call()
        .expect("normal preflight");
    assert_eq!(
        response.status().as_u16(),
        403,
        "an unpaired origin is still rejected on normal routes"
    );
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "normal routes must not grant an unpaired origin"
    );

    let response = request
        .options(&pair_url)
        .header("Origin", WEB_ORIGIN)
        .header("Access-Control-Request-Method", "POST")
        .call()
        .expect("web pair preflight");
    assert_eq!(response.status().as_u16(), 403);
    assert!(
        response
            .headers()
            .get("access-control-allow-origin")
            .is_none(),
        "web origins never preflight the pair route"
    );
}

#[test]
fn only_the_exact_pair_paths_are_exempt_from_paired_cors() {
    let api = start_api(ApiMode::Desktop);
    let extra = format!("http://{}{PAIR_REQUESTS}/one/extra", api.handle.addr);
    let response = agent()
        .options(&extra)
        .header("Origin", EXTENSION_A)
        .header("Access-Control-Request-Method", "GET")
        .call()
        .expect("non-pair preflight");
    assert_eq!(
        response.status().as_u16(),
        403,
        "only the two contract paths may use the pair CORS exemption"
    );
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
}

#[test]
fn pair_route_rejection_copy_names_the_required_scheme() {
    let api = start_api(ApiMode::Desktop);
    let response = agent()
        .post(format!("http://{}{PAIR_REQUESTS}", api.handle.addr))
        .header("Origin", WEB_ORIGIN)
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
        .expect("web pair request");
    let body = read_json(response);
    let message = body
        .pointer("/error/message")
        .and_then(serde_json::Value::as_str)
        .expect("error message");
    assert!(
        message.contains("chrome-extension://"),
        "the rejection must name the required origin scheme: {message}"
    );
    assert!(
        !message.contains("paired chrome extension"),
        "pair routes are for unpaired extensions too: {message}"
    );
}

#[test]
fn a_second_request_inside_the_cooldown_is_rate_limited() {
    let api = start_api(ApiMode::Desktop);
    create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);

    let response = agent()
        .post(format!("http://{}{PAIR_REQUESTS}", api.handle.addr))
        .header("Origin", EXTENSION_A)
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
        .expect("second pair request");
    assert_eq!(response.status().as_u16(), 429);
    assert_eq!(error_code(&read_json(response)), "rate_limited");
}

#[test]
fn polling_from_a_different_origin_is_not_found() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");

    let response = poll_pair(&api.handle, EXTENSION_B, id);
    assert_eq!(response.status().as_u16(), 404);
    assert_eq!(error_code(&read_json(response)), "not_found");
}

#[test]
fn approval_persists_the_origin_and_redelivers_the_token() {
    let api = start_api(ApiMode::Desktop);
    let mut updates = api.pairing().subscribe();
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id").to_string();

    let pending = api.pairing().pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, id);
    assert_eq!(pending[0].origin, EXTENSION_A);
    assert_eq!(pending[0].client_name, CLIENT_NAME);
    assert!(
        updates.has_changed().expect("watch"),
        "creating a request must notify the app channel"
    );
    let _ = updates.borrow_and_update();
    assert!(matches!(
        pending.first().map(|prompt| prompt.id.as_str()),
        Some(value) if value == id
    ));

    approve(&api.handle, &id);
    assert!(
        updates.has_changed().expect("watch"),
        "approval must notify the app channel"
    );
    assert_eq!(
        api.pairing().pending(),
        Vec::<lestuds_api::PairPrompt>::new()
    );

    let stored = Config::load(api.home.path()).expect("reload config");
    assert!(
        stored
            .paired_origins
            .iter()
            .any(|origin| origin == EXTENSION_A),
        "approval must persist the origin"
    );

    let response = poll_pair(&api.handle, EXTENSION_A, &id);
    assert_eq!(response.status().as_u16(), 200);
    let approved = read_json(response);
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["token"], api.token);
    assert_eq!(approved["api_url"].as_str().expect("api_url"), api.base());

    let response = poll_pair(&api.handle, EXTENSION_A, &id);
    let again = read_json(response);
    assert_eq!(
        again,
        serde_json::json!({
            "status": "approved",
            "token": api.token,
            "api_url": api.base(),
        }),
        "an approved poll is idempotent inside the 120 s window"
    );
}

#[test]
fn an_expired_request_polls_410_and_approval_leaves_no_origin() {
    let api = start_api_with_window(ApiMode::Desktop, Some(Duration::from_millis(200)));
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");
    std::thread::sleep(Duration::from_millis(350));

    let response = poll_pair(&api.handle, EXTENSION_A, id);
    assert_eq!(response.status().as_u16(), 410);
    assert_eq!(error_code(&read_json(response)), "pair_expired");

    let error = block_on(api.pairing().approve(id, OffsetDateTime::now_utc()))
        .expect_err("an expired request cannot be approved");
    assert!(matches!(error, PairingError::Expired), "error: {error:?}");
    let stored = Config::load(api.home.path()).expect("reload config");
    assert_eq!(stored.paired_origins, Vec::<String>::new());
}

#[test]
fn denial_leaves_no_origin_and_never_returns_a_token() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");

    deny(&api.handle, id);

    let stored = Config::load(api.home.path()).expect("reload config");
    assert!(!stored
        .paired_origins
        .iter()
        .any(|origin| origin == EXTENSION_A));

    let response = poll_pair(&api.handle, EXTENSION_A, id);
    assert_eq!(response.status().as_u16(), 200);
    let denied = read_json(response);
    assert_eq!(denied, serde_json::json!({ "status": "denied" }));
    assert!(denied.get("token").is_none());
}

#[test]
fn the_approved_origin_is_accepted_and_removal_revokes_it() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");
    approve(&api.handle, id);

    let response = authorized_items(&api.handle, &api.token, EXTENSION_A);
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(EXTENSION_A)
    );

    block_on(remove_paired_origin(
        api.home.path(),
        &api.handle.config,
        &api.handle.config_lock,
        EXTENSION_A,
    ))
    .expect("remove paired origin");

    let response = authorized_items(&api.handle, &api.token, EXTENSION_A);
    assert_eq!(
        response.status().as_u16(),
        403,
        "removed origins must be revoked"
    );
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());
    assert_eq!(error_code(&read_json(response)), "origin_not_allowed");

    let stored = Config::load(api.home.path()).expect("reload config");
    assert!(
        !stored
            .paired_origins
            .iter()
            .any(|origin| origin == EXTENSION_A),
        "removal must persist"
    );
}

#[test]
fn rotating_the_token_rejects_the_old_one_and_accepts_a_repaired_extension() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id");
    approve(&api.handle, id);

    let old = api.token.clone();
    let response = authorized_items(&api.handle, &old, EXTENSION_A);
    assert_eq!(response.status().as_u16(), 200);

    let rotated = block_on(api.handle.rotate_token()).expect("rotate token");
    let new = rotated.expose().to_string();
    assert_ne!(new, old);

    let response = authorized_items(&api.handle, &old, EXTENSION_A);
    assert_eq!(
        response.status().as_u16(),
        403,
        "the old token must stop working immediately"
    );
    assert_eq!(error_code(&read_json(response)), "invalid_token");

    let response = authorized_items(&api.handle, &new, EXTENSION_A);
    assert_eq!(
        response.status().as_u16(),
        200,
        "the new token must be accepted without re-pairing the token"
    );

    let stored = Config::load(api.home.path()).expect("reload config");
    assert!(
        stored
            .paired_origins
            .iter()
            .any(|origin| origin == EXTENSION_A),
        "rotation must retain paired origins"
    );
    let mode = std::fs::metadata(Token::path(api.home.path()))
        .expect("token metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "the rotated token must stay private");
    let on_disk = std::fs::read_to_string(Token::path(api.home.path())).expect("token file");
    assert_eq!(on_disk, new);

    // The extension that kept the old token is unauthorized until it pairs again.
    let repaired = create_pair(&api.handle, EXTENSION_B, CLIENT_NAME);
    let repaired_id = repaired["id"].as_str().expect("request id");
    approve(&api.handle, repaired_id);
    let polled = read_json(poll_pair(&api.handle, EXTENSION_B, repaired_id));
    assert_eq!(polled["status"], "approved");
    assert_eq!(polled["token"], new);
    let response = authorized_items(&api.handle, &new, EXTENSION_B);
    assert_eq!(response.status().as_u16(), 200);
}

#[test]
fn concurrent_approval_capture_default_and_settings_write_preserve_every_field() {
    let api = start_api(ApiMode::Desktop);
    let created = create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let id = created["id"].as_str().expect("request id").to_string();
    let manager = api.pairing().clone();
    let addr = api.handle.addr;
    let token = api.token.clone();
    let home = api.home.path().to_path_buf();
    let config = Arc::clone(&api.handle.config);
    let lock = Arc::clone(&api.handle.config_lock);

    // Pause every writer between its config read and save. Without one shared
    // ConfigLock all three read the same document and overwrite each other.
    let _hook = install_config_read_hook(|| std::thread::sleep(Duration::from_millis(60)));
    let barrier = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        let approval = {
            let manager = manager.clone();
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(manager.approve(&id, OffsetDateTime::now_utc())).expect("approve");
            })
        };
        let capture = {
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                let response = agent()
                    .post(format!("http://{addr}/api/v1/items"))
                    .header("Authorization", format!("Bearer {token}"))
                    .header("Content-Type", "application/json")
                    .send(
                        serde_json::json!({
                            "url": "https://example.com/concurrent",
                            "title": "Concurrent",
                            "section_name": "Concurrent Lane",
                        })
                        .to_string(),
                    )
                    .expect("capture");
                assert_eq!(response.status().as_u16(), 201);
            })
        };
        let settings = {
            let barrier = Arc::clone(&barrier);
            scope.spawn(move || {
                barrier.wait();
                block_on(update_config(&home, &config, &lock, |live| {
                    live.port = 19123;
                    live.auto_file_captures = true;
                }))
                .expect("settings write");
            })
        };

        approval.join().expect("approval thread");
        capture.join().expect("capture thread");
        settings.join().expect("settings thread");
    });

    let stored = Config::load(api.home.path()).expect("reload config");
    assert_eq!(stored.port, 19123, "settings port must survive");
    assert!(stored.auto_file_captures, "settings toggle must survive");
    assert!(
        stored
            .paired_origins
            .iter()
            .any(|origin| origin == EXTENSION_A),
        "approval must survive"
    );
    assert!(
        stored.default_section_id.is_some(),
        "the capture's last-used lane must survive"
    );

    let live = block_on(api.handle.config.read()).clone();
    assert_eq!(live, stored, "live and saved config must agree");
}

#[test]
fn headless_pairing_is_unavailable() {
    let api = start_api(ApiMode::Headless);
    let pair_url = format!("http://{}{PAIR_REQUESTS}", api.handle.addr);

    let response = agent()
        .post(&pair_url)
        .header("Origin", EXTENSION_A)
        .header("Content-Type", "application/json")
        .send(serde_json::json!({ "client_name": CLIENT_NAME }).to_string())
        .expect("headless pair request");
    assert_eq!(response.status().as_u16(), 503);
    assert_eq!(error_code(&read_json(response)), "pairing_unavailable");

    let response = agent()
        .get(format!("{pair_url}/any-id"))
        .header("Origin", EXTENSION_A)
        .call()
        .expect("headless pair poll");
    assert_eq!(response.status().as_u16(), 503);
    assert_eq!(error_code(&read_json(response)), "pairing_unavailable");
}

#[test]
fn client_names_are_length_capped_and_never_echoed_with_a_token() {
    let api = start_api(ApiMode::Desktop);
    let long_name = "x".repeat(500);
    let created = create_pair(&api.handle, EXTENSION_A, &long_name);
    assert_eq!(created["status"], "pending");

    let pending = api.pairing().pending();
    assert_eq!(pending.len(), 1);
    assert!(
        pending[0].client_name.len() <= 64,
        "client name length must be capped: {}",
        pending[0].client_name.len()
    );
}

#[test]
fn client_names_strip_control_and_bidi_characters() {
    let api = start_api(ApiMode::Desktop);
    create_pair(&api.handle, EXTENSION_A, " \u{202e}Chrome\u{200b}\n");

    let pending = api.pairing().pending();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].client_name, "Chrome");
}

#[test]
fn pending_prompts_have_no_token_field() {
    let api = start_api(ApiMode::Desktop);
    create_pair(&api.handle, EXTENSION_A, CLIENT_NAME);
    let pending: Vec<PairPrompt> = api.pairing().pending();
    let debug = format!("{pending:?}");
    assert!(
        !debug.contains(&api.token),
        "the token must not appear in prompt debug output"
    );
}

#[test]
fn an_unknown_poll_id_is_not_found() {
    let api = start_api(ApiMode::Desktop);
    let response = poll_pair(&api.handle, EXTENSION_A, "unknown");
    assert_eq!(response.status().as_u16(), 404);
    assert_eq!(error_code(&read_json(response)), "not_found");
}

#[test]
fn origin_validator_accepts_only_exact_chrome_extension_origins() {
    assert!(lestuds_api::is_valid_extension_origin(EXTENSION_A));
    assert!(lestuds_api::is_valid_extension_origin(EXTENSION_B));
    assert!(!lestuds_api::is_valid_extension_origin(WEB_ORIGIN));
    assert!(!lestuds_api::is_valid_extension_origin(
        "chrome-extension://"
    ));
    assert!(!lestuds_api::is_valid_extension_origin(
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(!lestuds_api::is_valid_extension_origin(
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(!lestuds_api::is_valid_extension_origin(
        "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaz"
    ));
    assert!(!lestuds_api::is_valid_extension_origin(
        "http://chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
}
