//! Contract tests for the M4 freshness review endpoints: runs, suggestions,
//! audits/verdicts and the unified review queue.
//!
//! These exercise the HTTP surface only. Validation, caps and dedup live in the
//! store; these tests pin the status codes, envelope and response shapes the
//! desktop, CLI and MCP clients rely on.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode, ChangeKind};
use lestuds_core::{ItemId, SectionId};
use lestuds_store::config::{CommandSpec, Config, Token};
use lestuds_store::Store;
use serde_json::Value;
use tokio::sync::{broadcast, RwLock};

const PAIRED_ORIGIN: &str = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const WEB_ORIGIN: &str = "https://evil.example";
const WRONG_TOKEN: &str = "not-the-real-token";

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

fn read_json(mut response: ureq::http::Response<ureq::Body>) -> Value {
    let body = response.body_mut().read_to_string().expect("response body");
    serde_json::from_str(&body).expect("json body")
}

fn error_code(value: &Value) -> &str {
    value
        .pointer("/error/code")
        .and_then(Value::as_str)
        .expect("error code")
}

fn api_config(home: &Path, port: u16) -> (ApiConfig, String) {
    let mut config = Config::load(home).expect("config");
    config.paired_origins.push(PAIRED_ORIGIN.to_string());

    let token = Token::load_or_create(home).expect("token");
    let exposed = token.expose().to_string();

    let mut store = Store::open(&home.join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    config.save(home).expect("save config");
    let (events, _receiver) = broadcast::channel(64);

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

fn start_api() -> (tempfile::TempDir, ApiHandle, String) {
    let home = tempfile::tempdir().expect("tempdir");
    let (config, token) = api_config(home.path(), 0);
    let handle = start(config).expect("start api");
    (home, handle, token)
}

fn base(handle: &ApiHandle) -> String {
    format!("http://{}", handle.addr)
}

fn get(handle: &ApiHandle, token: &str, path: &str) -> (u16, Value) {
    let response = agent()
        .get(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .call()
        .expect("authorized get");
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn get_raw(handle: &ApiHandle, token: &str, path: &str) -> ureq::http::Response<ureq::Body> {
    agent()
        .get(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .call()
        .expect("authorized get")
}

fn post_json(handle: &ApiHandle, token: &str, path: &str, body: &Value) -> (u16, Value) {
    let response = agent()
        .post(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .expect("authorized post");
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn post_empty(handle: &ApiHandle, token: &str, path: &str) -> (u16, Value) {
    let response = agent()
        .post(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .send_empty()
        .expect("authorized empty post");
    let status = response.status().as_u16();
    if status == 204 {
        (status, Value::Null)
    } else {
        (status, read_json(response))
    }
}

fn post_empty_json(handle: &ApiHandle, token: &str, path: &str) -> (u16, Value) {
    let response = agent()
        .post(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .header("Content-Type", "application/json")
        .send_empty()
        .expect("authorized empty json post");
    let status = response.status().as_u16();
    if status == 204 {
        (status, Value::Null)
    } else {
        (status, read_json(response))
    }
}

fn post_raw(
    handle: &ApiHandle,
    token: &str,
    path: &str,
    content_type: &str,
    body: &str,
) -> (u16, Value) {
    let response = agent()
        .post(format!("{}{path}", base(handle)))
        .header("Authorization", bearer(token))
        .header("Content-Type", content_type)
        .send(body)
        .expect("authorized raw post");
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn create_section(handle: &ApiHandle, token: &str, name: &str) -> SectionId {
    let (status, body) = post_json(
        handle,
        token,
        "/api/v1/sections",
        &serde_json::json!({
            "name": name,
        }),
    );
    assert_eq!(status, 201, "create section {name}");
    body["id"]
        .as_str()
        .expect("section id")
        .parse()
        .expect("uuid")
}

fn capture(
    handle: &ApiHandle,
    token: &str,
    section: Option<SectionId>,
    url: &str,
    title: &str,
) -> ItemId {
    let mut body = serde_json::json!({ "url": url, "title": title });
    if let Some(section) = section {
        body["section_id"] = Value::String(section.to_string());
    }
    let (status, item) = post_json(handle, token, "/api/v1/items", &body);
    assert_eq!(status, 201, "capture {url}");
    item["id"].as_str().expect("item id").parse().expect("uuid")
}

fn item(handle: &ApiHandle, token: &str, id: ItemId) -> (u16, Value) {
    get(handle, token, &format!("/api/v1/items/{id}"))
}

/// Configure a long-running command for both kinds so a contract test can drive
/// run state itself. The test API shuts the process down on drop.
fn configure_sleep_command(handle: &ApiHandle, section: SectionId) {
    let mut config = handle.config.blocking_write();
    config
        .section_commands
        .entry(section.to_string())
        .or_insert_with(|| CommandSpec {
            refresh: vec!["/bin/sleep".to_string(), "30".to_string()],
            audit: vec!["/bin/sleep".to_string(), "30".to_string()],
        });
}

fn create_run(handle: &ApiHandle, token: &str, kind: &str, section: SectionId) -> Value {
    configure_sleep_command(handle, section);
    let (status, run) = post_json(
        handle,
        token,
        "/api/v1/runs",
        &serde_json::json!({
            "kind": kind,
            "section_id": section.to_string(),
        }),
    );
    assert_eq!(status, 202, "create {kind} run");
    assert_eq!(run["status"], "running");
    run
}

fn finish_run(
    handle: &ApiHandle,
    token: &str,
    run_id: &str,
    status: &str,
    proposal_count: u32,
) -> (u16, Value) {
    post_json(
        handle,
        token,
        &format!("/api/v1/runs/{run_id}/finish"),
        &serde_json::json!({
            "status": status,
            "proposal_count": proposal_count,
        }),
    )
}

fn suggestion(url: &str, title: &str) -> Value {
    serde_json::json!({
        "url": url,
        "title": title,
        "medium": "article",
        "rationale": "worth reading",
    })
}

fn submit_suggestions(handle: &ApiHandle, token: &str, body: &Value) -> (u16, Value) {
    post_json(handle, token, "/api/v1/suggestions", body)
}

fn item_id_field(value: &Value) -> ItemId {
    value["item_id"]
        .as_str()
        .expect("item id field")
        .parse()
        .expect("uuid")
}

// ---------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------

#[test]
fn runs_create_list_get_and_finish() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");

    assert_eq!(
        get(&handle, &token, "/api/v1/runs").1,
        serde_json::json!([])
    );

    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id").to_string();
    assert_eq!(run["kind"], "refresh");
    assert_eq!(run["section_id"], section.to_string());
    assert_eq!(run["finished_at"], Value::Null);
    assert_eq!(run["log_excerpt"], Value::Null);
    assert_eq!(run["proposal_count"], 0);

    let (status, listed) = get(&handle, &token, &format!("/api/v1/runs?section={section}"));
    assert_eq!(status, 200);
    assert_eq!(listed.as_array().expect("runs").len(), 1);
    assert_eq!(listed[0]["id"], run["id"]);

    let (status, listed) = get(&handle, &token, "/api/v1/runs?kind=refresh");
    assert_eq!(status, 200);
    assert_eq!(listed.as_array().expect("runs").len(), 1);
    let (_, listed) = get(&handle, &token, "/api/v1/runs?kind=audit");
    assert_eq!(listed, serde_json::json!([]));

    let (status, fetched) = get(&handle, &token, &format!("/api/v1/runs/{run_id}"));
    assert_eq!(status, 200);
    assert_eq!(fetched["id"], run["id"]);

    let (status, finished) = post_json(
        &handle,
        &token,
        &format!("/api/v1/runs/{run_id}/finish"),
        &serde_json::json!({
            "status": "finished",
            "log_excerpt": "done",
            "proposal_count": 3,
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(finished["status"], "finished");
    assert_eq!(finished["log_excerpt"], "done");
    assert_eq!(finished["proposal_count"], 3);
    assert!(finished["finished_at"].is_string());

    let (status, body) = finish_run(&handle, &token, &run_id, "finished", 3);
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "run_not_running");

    let (status, body) = get(&handle, &token, &format!("/api/v1/runs/{}", ItemId::new()));
    assert_eq!(status, 404);
    assert_eq!(error_code(&body), "not_found");
}

#[test]
fn run_creation_validates_kind_section_and_status() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &serde_json::json!({
            "kind": "sideways",
            "section_id": section.to_string(),
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_run_kind");

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &serde_json::json!({
            "kind": "refresh",
            "section_id": "not-a-uuid",
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_section");

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &serde_json::json!({
            "kind": "refresh",
            "section_id": SectionId::new().to_string(),
        }),
    );
    assert_eq!(status, 404);
    assert_eq!(error_code(&body), "section_not_found");

    assert_eq!(get(&handle, &token, "/api/v1/runs?kind=sideways").0, 400);
    assert_eq!(get(&handle, &token, "/api/v1/runs?section=nope").0, 400);
    assert_eq!(get(&handle, &token, "/api/v1/runs/not-a-uuid").0, 400);

    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id");
    let (status, body) = finish_run(&handle, &token, run_id, "running", 0);
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_run_status");
    let (status, body) = finish_run(&handle, &token, run_id, "exploded", 0);
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_run_status");
}

#[test]
fn audits_alias_lists_only_audit_runs() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");

    let _refresh = create_run(&handle, &token, "refresh", section);
    let audit = create_run(&handle, &token, "audit", section);

    let (status, listed) = get(
        &handle,
        &token,
        &format!("/api/v1/audits?section={section}"),
    );
    assert_eq!(status, 200);
    let listed = listed.as_array().expect("audit runs");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], audit["id"]);
    assert_eq!(listed[0]["kind"], "audit");

    let (_, listed) = get(&handle, &token, "/api/v1/audits");
    assert_eq!(listed.as_array().expect("audit runs").len(), 1);
    assert_eq!(get(&handle, &token, "/api/v1/audits?section=nope").0, 400);
}

// ---------------------------------------------------------------------------
// Suggestions
// ---------------------------------------------------------------------------

#[test]
fn suggestions_insert_dedup_and_filter() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let existing = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/existing",
        "Existing article",
    );
    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [
                suggestion("https://example.com/new", "New article"),
                suggestion("https://example.com/existing", "Existing article"),
            ],
        }),
    );
    assert_eq!(status, 201);
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "pending");
    assert_eq!(items[0]["existing_item_id"], Value::Null);
    assert_eq!(items[1]["status"], "duplicate");
    assert_eq!(items[1]["existing_item_id"], existing.to_string());

    let (status, listed) = get(
        &handle,
        &token,
        &format!("/api/v1/suggestions?run={run_id}"),
    );
    assert_eq!(status, 200);
    assert_eq!(listed.as_array().expect("suggestions").len(), 2);

    let (_, listed) = get(&handle, &token, "/api/v1/suggestions?status=duplicate");
    assert_eq!(listed.as_array().expect("suggestions").len(), 1);

    // Re-posting the pending URL collides with the pending proposal, not an item.
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/new", "New article")],
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(body["items"][0]["status"], "duplicate");
    assert_eq!(body["items"][0]["existing_item_id"], Value::Null);

    assert_eq!(
        get(&handle, &token, "/api/v1/suggestions?status=bogus").0,
        400
    );
    assert_eq!(get(&handle, &token, "/api/v1/suggestions?run=nope").0, 400);
}

#[test]
fn suggestion_batch_validates_run_section_and_payload() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let other = create_section(&handle, &token, "Other");
    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [{
                "url": "https://example.com/no-rationale",
                "title": "No rationale",
                "medium": "article",
                "rationale": "   ",
            }],
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_suggestion");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [suggestion("not a url", "Bad url")],
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_suggestion");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": other.to_string(),
            "items": [suggestion("https://example.com/mismatch", "Mismatch")],
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_suggestion");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [{
                "url": "https://example.com/bad-medium",
                "title": "Bad medium",
                "medium": "scroll",
                "rationale": "why",
            }],
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_suggestion");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": ItemId::new().to_string(),
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/missing-run", "Missing run")],
        }),
    );
    assert_eq!(status, 404);
    assert_eq!(error_code(&body), "not_found");

    assert_eq!(finish_run(&handle, &token, run_id, "finished", 0).0, 200);
    let audit = create_run(&handle, &token, "audit", section);
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": audit["id"],
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/wrong-kind", "Wrong kind")],
        }),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "wrong_run_kind");

    let finished = create_run(&handle, &token, "refresh", section);
    let finished_id = finished["id"].as_str().expect("run id");
    assert_eq!(
        finish_run(&handle, &token, finished_id, "finished", 0).0,
        200
    );
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": finished_id,
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/finished", "Finished run")],
        }),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "run_not_running");
}

#[test]
fn suggestion_cap_is_atomic_and_returns_conflict() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id");

    let eleven: Vec<Value> = (0..11)
        .map(|index| {
            suggestion(
                &format!("https://example.com/cap-{index}"),
                &format!("Cap {index}"),
            )
        })
        .collect();
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": eleven,
        }),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "suggestion_cap");

    let (_, listed) = get(
        &handle,
        &token,
        &format!("/api/v1/suggestions?run={run_id}"),
    );
    assert_eq!(listed.as_array().expect("suggestions").len(), 0);

    let ten: Vec<Value> = (0..10)
        .map(|index| {
            suggestion(
                &format!("https://example.com/ok-{index}"),
                &format!("OK {index}"),
            )
        })
        .collect();
    let (status, _) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": ten,
        }),
    );
    assert_eq!(status, 201);

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/one-more", "One more")],
        }),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "suggestion_cap");
}

#[test]
fn ad_hoc_suggestion_run_is_created_and_finished() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let existing = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/known",
        "Known article",
    );

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [
                suggestion("https://example.com/fresh", "Fresh article"),
                suggestion("https://example.com/known", "Known article"),
            ],
        }),
    );
    assert_eq!(status, 201);
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "pending");
    assert_eq!(items[1]["status"], "duplicate");
    assert_eq!(items[1]["existing_item_id"], existing.to_string());
    let ad_hoc_run = items[0]["run_id"].as_str().expect("run id").to_string();

    let (status, runs) = get(
        &handle,
        &token,
        &format!("/api/v1/runs?kind=refresh&section={section}"),
    );
    assert_eq!(status, 200);
    let runs = runs.as_array().expect("runs");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["id"], ad_hoc_run);
    assert_eq!(runs[0]["status"], "finished");
    assert_eq!(runs[0]["proposal_count"], 2);
    assert!(runs[0]["finished_at"].is_string());

    // Decisions remain available after the producing run finished.
    let (status, accepted) = post_empty(
        &handle,
        &token,
        &format!(
            "/api/v1/suggestions/{}/accept",
            items[0]["id"].as_str().unwrap()
        ),
    );
    assert_eq!(status, 200);
    assert!(accepted["item_id"].is_string());
}

#[test]
fn ad_hoc_validation_failure_leaves_no_run() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [{
                "url": "https://example.com/bad",
                "title": "Bad",
                "medium": "article",
                "rationale": "",
            }],
        }),
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_suggestion");

    // Validation runs before the ad-hoc run is created, so a bad batch leaves
    // neither a failed run nor a suggestion behind.
    let (_, runs) = get(
        &handle,
        &token,
        &format!("/api/v1/runs?kind=refresh&section={section}"),
    );
    assert_eq!(runs.as_array().expect("runs").len(), 0);
    let (_, suggestions) = get(&handle, &token, "/api/v1/suggestions");
    assert_eq!(suggestions.as_array().expect("suggestions").len(), 0);
}

#[test]
fn pending_suggestions_are_capped_per_section_over_http() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");

    for batch in 0..3 {
        let items: Vec<Value> = (0..10)
            .map(|index| {
                suggestion(
                    &format!("https://example.com/pending-{batch}-{index}"),
                    &format!("pending{batch}x{index}"),
                )
            })
            .collect();
        let (status, _) = submit_suggestions(
            &handle,
            &token,
            &serde_json::json!({
                "section_id": section.to_string(),
                "items": items,
            }),
        );
        assert_eq!(status, 201);
    }

    let (_, runs) = get(
        &handle,
        &token,
        &format!("/api/v1/runs?kind=refresh&section={section}"),
    );
    assert_eq!(runs.as_array().expect("runs").len(), 3);

    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/one-too-many", "One too many")],
        }),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "suggestion_cap");
    let (_, runs) = get(
        &handle,
        &token,
        &format!("/api/v1/runs?kind=refresh&section={section}"),
    );
    assert_eq!(
        runs.as_array().expect("runs").len(),
        3,
        "a rejected ad-hoc batch must not create a run"
    );

    // Duplicates add no review load, so they are still accepted at the cap.
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/pending-0-0", "A duplicate headline")],
        }),
    );
    assert_eq!(status, 201);
    assert_eq!(body["items"][0]["status"], "duplicate");
}

#[test]
fn accepting_a_suggestion_queues_at_the_lane_tail() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let first = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/first",
        "First",
    );
    let (_, first_item) = item(&handle, &token, first);
    let first_priority = first_item["priority"].as_f64().expect("priority");

    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id");
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/accepted", "Accepted article")],
        }),
    );
    assert_eq!(status, 201);
    let suggestion_id = body["items"][0]["id"].as_str().expect("suggestion id");
    assert_eq!(finish_run(&handle, &token, run_id, "finished", 1).0, 200);

    let mut events = handle.events.subscribe();
    let (status, accepted) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/suggestions/{suggestion_id}/accept"),
    );
    assert_eq!(status, 200);
    let item_id = item_id_field(&accepted);
    let event = events.try_recv().expect("accept emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewDecided);
    assert_eq!(event.item_id, Some(item_id));
    assert_eq!(event.section_id, Some(section));

    let (status, created) = item(&handle, &token, item_id);
    assert_eq!(status, 200);
    assert_eq!(created["state"], "queued");
    assert_eq!(created["section_id"], section.to_string());
    assert_eq!(created["title"], "Accepted article");
    assert!(
        created["priority"].as_f64().expect("priority") > first_priority,
        "accepted suggestion must queue at the lane tail"
    );

    let (status, listed) = get(&handle, &token, "/api/v1/suggestions?status=accepted");
    assert_eq!(status, 200);
    let accepted_rows = listed.as_array().expect("suggestions");
    assert_eq!(accepted_rows.len(), 1);
    assert_eq!(accepted_rows[0]["existing_item_id"], item_id.to_string());

    let (status, body) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/suggestions/{suggestion_id}/accept"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "suggestion_not_pending");

    let (status, body) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/suggestions/{suggestion_id}/reject"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "suggestion_not_pending");
}

#[test]
fn rejecting_a_suggestion_leaves_no_item() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id");
    let (_, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "run_id": run_id,
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/rejected", "Rejected")],
        }),
    );
    let suggestion_id = body["items"][0]["id"].as_str().expect("suggestion id");

    let (status, _) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/suggestions/{suggestion_id}/reject"),
    );
    assert_eq!(status, 204);

    let (status, body) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/suggestions/{suggestion_id}/accept"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "suggestion_not_pending");

    let (_, items) = get(&handle, &token, &format!("/api/v1/items?section={section}"));
    assert_eq!(items["items"].as_array().expect("items").len(), 0);
}

// ---------------------------------------------------------------------------
// Audits and verdicts
// ---------------------------------------------------------------------------

fn verdict(item_id: ItemId, grade: &str, action: &str, reason: &str) -> Value {
    serde_json::json!({
        "item_id": item_id.to_string(),
        "grade": grade,
        "reason": reason,
        "proposed_action": action,
    })
}

fn submit_audit(
    handle: &ApiHandle,
    token: &str,
    run_id: &str,
    verdicts: Vec<Value>,
) -> (u16, Value) {
    post_json(
        handle,
        token,
        "/api/v1/audits",
        &serde_json::json!({
            "run_id": run_id,
            "verdicts": Value::Array(verdicts),
        }),
    )
}

#[test]
fn verdicts_list_filters_and_archive_accept() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/check",
        "Check me",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");

    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "dated", "archive", "Stale")],
    );
    assert_eq!(status, 201);
    let verdict_id = body["items"][0]["id"].as_str().expect("verdict id");
    assert_eq!(body["items"][0]["status"], "pending");
    assert_eq!(body["items"][0]["proposed_action"], "archive");

    let (status, listed) = get(
        &handle,
        &token,
        &format!("/api/v1/verdicts?section={section}"),
    );
    assert_eq!(status, 200);
    assert_eq!(listed.as_array().expect("verdicts").len(), 1);
    let (_, listed) = get(&handle, &token, "/api/v1/verdicts?status=pending");
    assert_eq!(listed.as_array().expect("verdicts").len(), 1);
    assert_eq!(get(&handle, &token, "/api/v1/verdicts?status=bogus").0, 400);
    assert_eq!(get(&handle, &token, "/api/v1/verdicts?section=nope").0, 400);

    // Decisions work after the audit run finished.
    assert_eq!(finish_run(&handle, &token, audit_id, "finished", 1).0, 200);
    // An absent accept body defaults confirm=false, which is fine for archive.
    let (status, accepted) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
    );
    assert_eq!(status, 200);
    assert_eq!(accepted["item_id"], Value::Null);
    let (_, archived) = item(&handle, &token, item_id);
    assert_eq!(archived["state"], "archived");

    let (status, body) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "verdict_not_pending");
}

#[test]
fn delete_verdict_requires_confirmation_and_dismiss_leaves_item() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let doomed = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/doomed",
        "Doomed",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (_, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(doomed, "broken", "delete", "Link rot")],
    );
    let verdict_id = body["items"][0]["id"].as_str().expect("verdict id");

    // An empty body means confirm=false, even with a JSON content type, so a
    // delete verdict stays put.
    let (status, body) = post_empty_json(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "confirmation_required");
    assert_eq!(item(&handle, &token, doomed).0, 200);

    let kept = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/kept",
        "Kept",
    );
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(kept, "broken", "delete", "Maybe")],
    );
    assert_eq!(status, 201);
    let dismissed_id = body["items"][0]["id"].as_str().expect("verdict id");
    let (status, _) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{dismissed_id}/dismiss"),
    );
    assert_eq!(status, 204);
    assert_eq!(item(&handle, &token, kept).0, 200);

    let (status, body) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{dismissed_id}/dismiss"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "verdict_not_pending");

    let (status, _) = post_json(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
        &serde_json::json!({ "confirm": true }),
    );
    assert_eq!(status, 200);
    assert_eq!(item(&handle, &token, doomed).0, 404);
}

#[test]
fn optional_verdict_accept_parses_json_content_types_case_insensitively() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/case-type",
        "Case type",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (_, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "dated", "archive", "Old")],
    );
    let verdict_id = body["items"][0]["id"].as_str().expect("verdict id");

    let (status, accepted) = post_raw(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
        "Application/JSON; charset=utf-8",
        "{}",
    );
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["item_id"], Value::Null);
}

#[test]
fn malformed_optional_verdict_accept_body_is_invalid_json() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/bad-body",
        "Bad body",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (_, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "dated", "archive", "Old")],
    );
    let verdict_id = body["items"][0]["id"].as_str().expect("verdict id");

    let (status, body) = post_raw(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
        "application/json",
        "{",
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_json");

    // The malformed request did not decide the verdict.
    let (_, listed) = get(
        &handle,
        &token,
        &format!("/api/v1/verdicts?section={section}"),
    );
    assert_eq!(listed.as_array().expect("verdicts")[0]["status"], "pending");
}

#[test]
fn replace_verdict_archives_and_keeps_lane_and_priority() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let old = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/old",
        "Old article",
    );
    let (_, old_item) = item(&handle, &token, old);
    let old_priority = old_item["priority"].as_f64().expect("priority");

    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![serde_json::json!({
            "item_id": old.to_string(),
            "grade": "superseded",
            "reason": "Newer edition",
            "replacement_url": "https://example.com/new-edition",
            "proposed_action": "replace",
        })],
    );
    assert_eq!(status, 201);
    let verdict_id = body["items"][0]["id"].as_str().expect("verdict id");

    let (status, accepted) = post_json(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{verdict_id}/accept"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 200);
    let replacement_id = item_id_field(&accepted);

    let (_, archived) = item(&handle, &token, old);
    assert_eq!(archived["state"], "archived");
    let (status, replacement) = item(&handle, &token, replacement_id);
    assert_eq!(status, 200);
    assert_eq!(replacement["state"], "queued");
    assert_eq!(replacement["section_id"], section.to_string());
    assert_eq!(replacement["url"], "https://example.com/new-edition");
    assert_eq!(
        replacement["priority"].as_f64().expect("priority"),
        old_priority
    );
}

#[test]
fn audit_submission_validates_kind_caps_and_payload() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/audit-target",
        "Audit target",
    );

    let refresh = create_run(&handle, &token, "refresh", section);
    let (status, body) = submit_audit(
        &handle,
        &token,
        refresh["id"].as_str().expect("run id"),
        vec![verdict(item_id, "fresh", "none", "Fine")],
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "wrong_run_kind");

    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(ItemId::new(), "fresh", "none", "Ghost")],
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_verdict");

    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "fresh", "replace", "No url")],
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_verdict");

    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![serde_json::json!({
            "item_id": item_id.to_string(),
            "grade": "mouldy",
            "reason": "Bad grade",
            "proposed_action": "none",
        })],
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_grade");

    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![serde_json::json!({
            "item_id": item_id.to_string(),
            "grade": "fresh",
            "reason": "Bad action",
            "proposed_action": "explode",
        })],
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_action");

    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![serde_json::json!({
            "item_id": "not-a-uuid",
            "grade": "fresh",
            "reason": "Bad id",
            "proposed_action": "none",
        })],
    );
    assert_eq!(status, 400);
    assert_eq!(error_code(&body), "invalid_item_id");

    let (status, body) = submit_audit(
        &handle,
        &token,
        &ItemId::new().to_string(),
        vec![verdict(item_id, "fresh", "none", "Missing run")],
    );
    assert_eq!(status, 404);
    assert_eq!(error_code(&body), "not_found");

    assert_eq!(finish_run(&handle, &token, audit_id, "finished", 0).0, 200);
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "fresh", "none", "Finished")],
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "run_not_running");
}

#[test]
fn audit_cap_is_returned_as_conflict() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/capped",
        "Capped",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");

    let too_many: Vec<Value> = (0..51)
        .map(|_| verdict(item_id, "dated", "archive", "Stale"))
        .collect();
    let (status, body) = submit_audit(&handle, &token, audit_id, too_many);
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "audit_cap");
    let (_, listed) = get(
        &handle,
        &token,
        &format!("/api/v1/verdicts?section={section}"),
    );
    assert_eq!(listed.as_array().expect("verdicts").len(), 0);
}

// ---------------------------------------------------------------------------
// Review queue, auth and envelopes
// ---------------------------------------------------------------------------

#[test]
fn reviews_return_pending_suggestions_and_verdicts_with_display_fields() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let existing = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/existing-review",
        "Existing review item",
    );

    let (status, first) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/review-one", "Review one")],
        }),
    );
    assert_eq!(status, 201);
    let first_id = first["items"][0]["id"].as_str().expect("suggestion id");
    let (status, second) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [
                suggestion("https://example.com/review-two", "Review two"),
                suggestion("https://example.com/existing-review", "Existing review item"),
            ],
        }),
    );
    assert_eq!(status, 201);
    let second_id = second["items"][0]["id"].as_str().expect("suggestion id");
    assert_eq!(second["items"][1]["status"], "duplicate");

    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (status, audit_body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(existing, "dated", "archive", "A bit old")],
    );
    assert_eq!(status, 201);
    let verdict_id = audit_body["items"][0]["id"].as_str().expect("verdict id");
    assert_eq!(finish_run(&handle, &token, audit_id, "finished", 1).0, 200);

    let (status, reviews) = get(&handle, &token, "/api/v1/reviews?status=pending");
    assert_eq!(status, 200);
    let suggestions = reviews["suggestions"].as_array().expect("suggestions");
    assert_eq!(suggestions.len(), 2);
    assert_eq!(suggestions[0]["id"], first_id);
    assert_eq!(suggestions[1]["id"], second_id);
    assert_eq!(suggestions[0]["section_name"], "Reading");
    assert_eq!(suggestions[0]["title"], "Review one");

    let verdicts = reviews["verdicts"].as_array().expect("verdicts");
    assert_eq!(verdicts.len(), 1);
    assert_eq!(verdicts[0]["id"], verdict_id);
    assert_eq!(verdicts[0]["section_name"], "Reading");
    assert_eq!(verdicts[0]["item_title"], "Existing review item");

    // Default status is pending, and decided rows leave the pending queue.
    assert_eq!(
        get(&handle, &token, "/api/v1/reviews").1["suggestions"]
            .as_array()
            .expect("suggestions")
            .len(),
        2
    );
    assert_eq!(
        post_empty(
            &handle,
            &token,
            &format!("/api/v1/suggestions/{first_id}/reject")
        )
        .0,
        204
    );
    let (_, pending) = get(&handle, &token, "/api/v1/reviews?status=pending");
    assert_eq!(
        pending["suggestions"]
            .as_array()
            .expect("suggestions")
            .len(),
        1
    );
    let (_, all) = get(&handle, &token, "/api/v1/reviews?status=all");
    let all_suggestions = all["suggestions"].as_array().expect("suggestions");
    assert_eq!(all_suggestions.len(), 3, "all includes the duplicate row");
    assert!(all_suggestions
        .iter()
        .any(|entry| entry["status"] == "duplicate"));
    assert_eq!(get(&handle, &token, "/api/v1/reviews?status=bogus").0, 400);
}

#[test]
fn freshness_routes_inherit_auth_and_cors() {
    let (_home, handle, token) = start_api();

    let response = agent()
        .get(format!("{}/api/v1/runs", base(&handle)))
        .call()
        .expect("missing token");
    assert_eq!(response.status(), 401);
    assert_eq!(error_code(&read_json(response)), "unauthorized");

    let response = agent()
        .get(format!("{}/api/v1/runs", base(&handle)))
        .header("Authorization", bearer(WRONG_TOKEN))
        .call()
        .expect("wrong token");
    assert_eq!(response.status(), 403);
    assert_eq!(error_code(&read_json(response)), "invalid_token");

    let response = agent()
        .get(format!("{}/api/v1/reviews", base(&handle)))
        .header("Origin", WEB_ORIGIN)
        .header("Authorization", bearer(&token))
        .call()
        .expect("web origin");
    assert_eq!(response.status(), 403);
    assert!(response
        .headers()
        .get("access-control-allow-origin")
        .is_none());

    let response = get_raw(&handle, &token, "/api/v1/reviews");
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        None,
        "no origin header means no CORS grant"
    );

    let response = agent()
        .get(format!("{}/api/v1/runs", base(&handle)))
        .header("Origin", PAIRED_ORIGIN)
        .header("Authorization", bearer(&token))
        .call()
        .expect("paired origin");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("access-control-allow-origin")
            .and_then(|value| value.to_str().ok()),
        Some(PAIRED_ORIGIN)
    );

    // The preflight path covers the new POST routes too.
    let response = agent()
        .options(format!("{}/api/v1/suggestions", base(&handle)))
        .header("Origin", PAIRED_ORIGIN)
        .header("Access-Control-Request-Method", "POST")
        .call()
        .expect("preflight");
    assert_eq!(response.status(), 204);
}

#[test]
fn malformed_json_uses_the_error_envelope() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");

    let response = agent()
        .post(format!("{}/api/v1/runs", base(&handle)))
        .header("Authorization", bearer(&token))
        .header("Content-Type", "application/json")
        .send("{")
        .expect("malformed run body");
    assert_eq!(response.status(), 400);
    let body = read_json(response);
    assert_eq!(error_code(&body), "invalid_json");
    assert!(body.pointer("/error/message").is_some());

    let response = agent()
        .post(format!("{}/api/v1/suggestions", base(&handle)))
        .header("Authorization", bearer(&token))
        .header("Content-Type", "application/json")
        .send(
            serde_json::json!({
                "section_id": section.to_string(),
                "items": "not an array",
            })
            .to_string(),
        )
        .expect("malformed suggestion body");
    assert_eq!(response.status(), 400);
    assert_eq!(error_code(&read_json(response)), "invalid_json");

    let response = agent()
        .post(format!("{}/api/v1/audits", base(&handle)))
        .header("Authorization", bearer(&token))
        .send(serde_json::json!({ "run_id": "x" }).to_string())
        .expect("missing content type");
    assert_eq!(response.status(), 400);
    assert_eq!(error_code(&read_json(response)), "invalid_json");

    let response = agent()
        .post(format!("{}/api/v1/suggestions", base(&handle)))
        .header("Authorization", bearer(&token))
        .header("Content-Type", "application/json")
        .send(
            serde_json::json!({
                "items": [suggestion("https://example.com/no-section", "No section")],
            })
            .to_string(),
        )
        .expect("missing section");
    assert_eq!(response.status(), 400);
    assert_eq!(error_code(&read_json(response)), "section_required");
}

#[test]
fn finish_run_missing_body_fields_default() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id").to_string();

    let (status, finished) = post_json(
        &handle,
        &token,
        &format!("/api/v1/runs/{run_id}/finish"),
        &serde_json::json!({ "status": "failed" }),
    );
    assert_eq!(status, 200);
    assert_eq!(finished["status"], "failed");
    assert_eq!(finished["proposal_count"], 0);
    assert_eq!(finished["log_excerpt"], Value::Null);
    assert!(finished["finished_at"].is_string());
}

#[test]
fn audit_batch_rejects_an_item_from_another_section() {
    let (_home, handle, token) = start_api();
    let audited = create_section(&handle, &token, "Audited");
    let elsewhere = create_section(&handle, &token, "Elsewhere");
    let item_id = capture(
        &handle,
        &token,
        Some(elsewhere),
        "https://example.com/wrong-section",
        "Wrong section",
    );
    let audit = create_run(&handle, &token, "audit", audited);
    let audit_id = audit["id"].as_str().expect("audit id");

    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "dated", "archive", "Stale")],
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "verdict_section_mismatch");

    for section in [audited, elsewhere] {
        let (_, listed) = get(
            &handle,
            &token,
            &format!("/api/v1/verdicts?section={section}"),
        );
        assert_eq!(
            listed.as_array().expect("verdicts").len(),
            0,
            "no verdict was written for {section}"
        );
    }
}

#[test]
fn proposals_and_run_changes_emit_review_events() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let mut events = handle.events.subscribe();

    // An ad-hoc refresh posts proposals without a run lifecycle call.
    let (status, _body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/proposals-event", "Proposal event")],
        }),
    );
    assert_eq!(status, 201);
    let event = events.try_recv().expect("ad-hoc suggestions emit an event");
    assert_eq!(event.kind, ChangeKind::ReviewProposed);
    assert_eq!(event.item_id, None);
    assert_eq!(event.section_id, Some(section));

    // Creating a run changes the queue's run banner and pending state.
    let run = create_run(&handle, &token, "refresh", section);
    let run_id = run["id"].as_str().expect("run id").to_string();
    let event = events.try_recv().expect("run create emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewProposed);
    assert_eq!(event.section_id, Some(section));

    // Finishing a run changes the proposal count and terminal state.
    assert_eq!(finish_run(&handle, &token, &run_id, "finished", 1).0, 200);
    let event = events.try_recv().expect("run finish emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewProposed);
    assert_eq!(event.section_id, Some(section));

    // An audit batch is a review-queue proposal too.
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/audit-event-target",
        "Audit event target",
    );
    // Subscribe after the capture so its `Captured` event cannot be mistaken
    // for either audit event below. Draining the create event first makes the
    // submit assertion depend only on `POST /audits`.
    let mut audit_events = handle.events.subscribe();
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("audit id");
    let event = audit_events
        .try_recv()
        .expect("audit create emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewProposed);
    assert_eq!(event.section_id, Some(section));
    let (status, _) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "dated", "archive", "Stale")],
    );
    assert_eq!(status, 201);
    let event = audit_events.try_recv().expect("audit batch emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewProposed);
    assert_eq!(event.item_id, None);
    assert_eq!(event.section_id, Some(section));
}

#[test]
fn review_decisions_emit_targeted_events() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let judged = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/event-target",
        "Event target",
    );

    // A rejected suggestion refreshes the section even though no item changed.
    let (status, body) = submit_suggestions(
        &handle,
        &token,
        &serde_json::json!({
            "section_id": section.to_string(),
            "items": [suggestion("https://example.com/reject-event", "Reject event")],
        }),
    );
    assert_eq!(status, 201);
    let suggestion_id = body["items"][0]["id"].as_str().expect("suggestion id");

    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![
            verdict(judged, "dated", "archive", "Stale"),
            verdict(judged, "fresh", "none", "Fine"),
        ],
    );
    assert_eq!(status, 201);
    let archive_id = body["items"][0]["id"].as_str().expect("verdict id");
    let dismiss_id = body["items"][1]["id"].as_str().expect("verdict id");

    let mut events = handle.events.subscribe();
    assert_eq!(
        post_empty(
            &handle,
            &token,
            &format!("/api/v1/suggestions/{suggestion_id}/reject")
        )
        .0,
        204
    );
    let event = events.try_recv().expect("reject emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewDecided);
    assert_eq!(event.item_id, None);
    assert_eq!(event.section_id, Some(section));

    assert_eq!(
        post_empty(
            &handle,
            &token,
            &format!("/api/v1/verdicts/{archive_id}/accept")
        )
        .0,
        200
    );
    let event = events.try_recv().expect("verdict accept emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewDecided);
    assert_eq!(event.item_id, Some(judged));
    assert_eq!(event.section_id, Some(section));

    assert_eq!(
        post_empty(
            &handle,
            &token,
            &format!("/api/v1/verdicts/{dismiss_id}/dismiss")
        )
        .0,
        204
    );
    let event = events.try_recv().expect("verdict dismiss emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewDecided);
    assert_eq!(event.item_id, Some(judged));
    assert_eq!(event.section_id, Some(section));
}

#[test]
fn deleting_an_item_dismisses_sibling_verdicts_over_http() {
    let (_home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/about-to-go",
        "About to go",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![
            verdict(item_id, "broken", "delete", "Link rot"),
            verdict(item_id, "fresh", "none", "Still cited elsewhere"),
        ],
    );
    assert_eq!(status, 201);
    let delete_id = body["items"][0]["id"].as_str().expect("verdict id");
    let none_id = body["items"][1]["id"].as_str().expect("verdict id");

    let (status, _) = post_json(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{delete_id}/accept"),
        &serde_json::json!({ "confirm": true }),
    );
    assert_eq!(status, 200);
    assert_eq!(item(&handle, &token, item_id).0, 404);

    // The pending sibling about the same item was dismissed in the same
    // transaction, so it can no longer be applied.
    let (status, body) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{none_id}/accept"),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "verdict_not_pending");
}

#[test]
fn accepting_a_verdict_tolerates_a_missing_item_when_enriching_the_event() {
    let (home, handle, token) = start_api();
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        Some(section),
        "https://example.com/about-to-go",
        "About to go",
    );
    let audit = create_run(&handle, &token, "audit", section);
    let audit_id = audit["id"].as_str().expect("run id");
    let (status, body) = submit_audit(
        &handle,
        &token,
        audit_id,
        vec![verdict(item_id, "fresh", "none", "Still cited elsewhere")],
    );
    assert_eq!(status, 201);
    let none_id = body["items"][0]["id"].as_str().expect("verdict id");

    // Simulate a legacy orphan row: an item removed by an older build that did
    // not dismiss pending verdicts. The ledger keeps the pending row.
    let conn = rusqlite::Connection::open(home.path().join("lestuds.db")).expect("database");
    conn.execute("DELETE FROM items WHERE id = ?1", [item_id.to_string()])
        .expect("direct delete");

    let mut events = handle.events.subscribe();
    let (status, accepted) = post_empty(
        &handle,
        &token,
        &format!("/api/v1/verdicts/{none_id}/accept"),
    );
    assert_eq!(status, 200);
    assert_eq!(accepted["item_id"], Value::Null);
    let event = events.try_recv().expect("accept emits an event");
    assert_eq!(event.kind, ChangeKind::ReviewDecided);
    assert_eq!(event.item_id, Some(item_id));
    assert_eq!(event.section_id, None);
}
