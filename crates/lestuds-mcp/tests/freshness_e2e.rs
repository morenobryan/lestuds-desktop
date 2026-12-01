//! M4 acceptance for the real `lestuds-mcp` binary against the real loopback API.
//!
//! The test starts the HTTP API on a temporary home, spawns the MCP server with
//! `LESTUDS_HOME` pointed at that home, and speaks line-delimited JSON-RPC over
//! its stdin/stdout. A proposal submitted with `tools/call` must appear in
//! `/reviews`; the default surface must not offer accept; enabling
//! `allow_review_actions` in the config file must make accept work end to end.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::{
    io::Write as _,
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};

use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode, COMMAND_TIMEOUT};
use lestuds_core::{SectionId, SectionKind, UuidGen};
use lestuds_store::{
    config::{Config, Token},
    Store,
};
use serde_json::{json, Value};
use tokio::sync::{broadcast, RwLock};

const DEFAULT_TOOLS: [&str; 7] = [
    "add_item",
    "get_item_content",
    "list_review_queue",
    "list_sections",
    "search_items",
    "submit_audit",
    "submit_suggestions",
];

struct TestApi {
    _home: tempfile::TempDir,
    home: std::path::PathBuf,
    handle: ApiHandle,
    token: String,
    section: SectionId,
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    listener.local_addr().expect("addr").port()
}

fn start_api() -> TestApi {
    let home = tempfile::tempdir().expect("tempdir");
    let port = free_port();
    let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let section = store
        .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
        .expect("section")
        .id;
    drop(store);

    Config {
        port,
        ..Config::default()
    }
    .save(home.path())
    .expect("save config");
    let token = Token::load_or_create(home.path()).expect("token");
    let exposed = token.expose().to_string();
    let (events, _receiver) = broadcast::channel(64);
    let handle = start(ApiConfig {
        home: home.path().to_path_buf(),
        store: Arc::new(Store::open(&home.path().join("lestuds.db")).expect("store")),
        port,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(Config::load(home.path()).expect("config"))),
        config_lock: Arc::new(tokio::sync::Mutex::new(())),
        events,
        extraction_gate: lestuds_api::ExtractionGate::default(),
        extraction_trigger: Arc::new(tokio::sync::Notify::new()),
        mode: ApiMode::Desktop,
        pairing: None,
        command_timeout: COMMAND_TIMEOUT,
        canonical_port: None,
    })
    .expect("start api");
    TestApi {
        home: home.path().to_path_buf(),
        _home: home,
        handle,
        token: exposed,
        section,
    }
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "tests pass json! literals directly to the request helper"
)]
fn request(id: u64, method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "tests pass json! literals directly to the request helper"
)]
fn call(id: u64, name: &str, arguments: Value) -> Value {
    request(
        id,
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    )
}

fn run_mcp(home: &Path, lines: &[Value]) -> (Vec<Value>, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lestuds-mcp"))
        .env("LESTUDS_HOME", home)
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "")
        .env("no_proxy", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lestuds-mcp");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for line in lines {
            writeln!(stdin, "{line}").expect("write MCP request");
        }
    }
    drop(child.stdin.take());
    let output = child.wait_with_output().expect("MCP output");
    assert!(
        output.status.success(),
        "lestuds-mcp exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let stderr = String::from_utf8(output.stderr).expect("utf-8 stderr");
    let responses = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON-RPC response"))
        .collect();
    (responses, stdout, stderr)
}

fn response_for(responses: &[Value], id: u64) -> &Value {
    responses
        .iter()
        .find(|response| response["id"] == id)
        .expect("response for request id")
}

fn text_json(response: &Value) -> Value {
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("tool result text");
    serde_json::from_str(text).expect("tool result JSON")
}

fn tool_names(response: &Value) -> Vec<String> {
    response["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name").to_string())
        .collect()
}

fn initialize() -> Value {
    request(
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "freshness-e2e", "version": "0"},
        }),
    )
}

fn get_item(api: &TestApi, item_id: &str) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    let response = agent
        .get(format!("http://{}/api/v1/items/{item_id}", api.handle.addr))
        .header("Authorization", format!("Bearer {}", api.token))
        .call()
        .expect("authorized item get");
    let status = response.status().as_u16();
    let mut response = response;
    let body = response.body_mut().read_to_string().expect("item body");
    (status, serde_json::from_str(&body).expect("item JSON"))
}

#[test]
fn mcp_submits_to_review_and_accept_is_opt_in() {
    let api = start_api();

    let first = run_mcp(
        &api.home,
        &[
            initialize(),
            request(2, "tools/list", json!({})),
            call(
                3,
                "submit_suggestions",
                json!({
                    "section_id": api.section.to_string(),
                    "items": [{
                        "url": "https://example.com/mcp-e2e",
                        "title": "MCP e2e proposal",
                        "medium": "article",
                        "rationale": "Submitted through the real MCP binary.",
                    }],
                }),
            ),
            call(4, "list_review_queue", json!({})),
            call(
                5,
                "accept_suggestion",
                json!({"suggestion_id": "00000000-0000-4000-8000-000000000000"}),
            ),
        ],
    );
    let (responses, stdout, stderr) = first;

    let names = tool_names(response_for(&responses, 2));
    assert_eq!(names.len(), DEFAULT_TOOLS.len(), "{names:?}");
    for name in DEFAULT_TOOLS {
        assert!(
            names.iter().any(|tool| tool == name),
            "{name} missing: {names:?}"
        );
    }
    for name in ["accept_suggestion", "accept_verdict", "dismiss_verdict"] {
        assert!(
            !names.iter().any(|tool| tool == name),
            "{name} must be opt-in"
        );
    }

    let submitted = text_json(response_for(&responses, 3));
    assert_eq!(submitted["items"][0]["status"], "pending", "{submitted}");
    let suggestion_id = submitted["items"][0]["id"]
        .as_str()
        .expect("suggestion id")
        .to_string();
    let queue = text_json(response_for(&responses, 4));
    assert_eq!(
        queue["suggestions"].as_array().expect("suggestions").len(),
        1
    );
    assert_eq!(queue["suggestions"][0]["id"], suggestion_id);
    assert_eq!(queue["suggestions"][0]["title"], "MCP e2e proposal");

    let refused = response_for(&responses, 5);
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(refused.get("result").is_none(), "{refused}");
    assert!(!stdout.contains(&api.token), "stdout leaked the token");
    assert!(!stderr.contains(&api.token), "stderr leaked the token");

    let mut config = Config::load(&api.home).expect("config");
    config.allow_review_actions = true;
    config.save(&api.home).expect("save opt-in config");

    let (responses, _, _) = run_mcp(
        &api.home,
        &[
            initialize(),
            request(2, "tools/list", json!({})),
            call(
                3,
                "accept_suggestion",
                json!({"suggestion_id": suggestion_id}),
            ),
            call(4, "list_review_queue", json!({})),
        ],
    );
    let names = tool_names(response_for(&responses, 2));
    for name in ["accept_suggestion", "accept_verdict", "dismiss_verdict"] {
        assert!(
            names.iter().any(|tool| tool == name),
            "{name} missing: {names:?}"
        );
    }

    let accepted = response_for(&responses, 3);
    assert_eq!(accepted["result"]["isError"], false, "{accepted}");
    let accepted = text_json(accepted);
    let item_id = accepted["item_id"].as_str().expect("item id");
    let (status, item) = get_item(&api, item_id);
    assert_eq!(status, 200, "{item}");
    assert_eq!(item["state"], "queued", "{item}");
    assert_eq!(item["section_id"], api.section.to_string(), "{item}");

    let queue = text_json(response_for(&responses, 4));
    assert!(
        queue["suggestions"]
            .as_array()
            .expect("suggestions")
            .is_empty(),
        "the accepted proposal left the pending queue: {queue}"
    );
}
