//! Contract tests for the stdio MCP server and its loopback API proxy.
//!
//! The HTTP side is a loopback `tiny_http` fixture, so every test pins the
//! method, path, bearer header and body the API sees as well as the JSON-RPC
//! shape the MCP client receives.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use lestuds_mcp::client::ApiClient;
use lestuds_mcp::server::McpServer;
use lestuds_mcp::tools::ToolRegistry;
use lestuds_store::config::{Config, Token};
use serde_json::{json, Value};
use tiny_http::{Header, Response, Server};

const DEFAULT_TOOLS: [&str; 7] = [
    "add_item",
    "get_item_content",
    "list_review_queue",
    "list_sections",
    "search_items",
    "submit_audit",
    "submit_suggestions",
];

const REVIEW_TOOLS: [&str; 3] = ["accept_suggestion", "accept_verdict", "dismiss_verdict"];

/// One scripted HTTP response for the loopback fixture.
struct MockResponse {
    status: u16,
    body: String,
}

impl MockResponse {
    #[allow(
        clippy::needless_pass_by_value,
        reason = "tests pass json! literals directly to the fixture"
    )]
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            body: body.to_string(),
        }
    }

    const fn empty(status: u16) -> Self {
        Self {
            status,
            body: String::new(),
        }
    }
}

/// What the API saw, recorded before the fixture answers.
#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    url: String,
    authorization: Option<String>,
    content_type: Option<String>,
    body: String,
}

struct MockApi {
    base: String,
    port: u16,
    server: Arc<Server>,
    records: Arc<Mutex<Vec<Recorded>>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl MockApi {
    fn start(responses: Vec<MockResponse>) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("mock API"));
        let base = format!("http://{}", server.server_addr());
        let port = server.server_addr().to_ip().expect("IP listener").port();
        let records = Arc::new(Mutex::new(Vec::new()));
        let cloned = Arc::clone(&server);
        let recorded = Arc::clone(&records);
        let thread = thread::spawn(move || {
            for response in responses {
                let Ok(Some(mut request)) = cloned.recv_timeout(Duration::from_secs(5)) else {
                    break;
                };
                let method = request.method().as_str().to_string();
                let url = request.url().to_string();
                let authorization = header(&request, "Authorization");
                let content_type = header(&request, "Content-Type");
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                recorded.lock().expect("records").push(Recorded {
                    method,
                    url,
                    authorization,
                    content_type,
                    body,
                });
                let content_type =
                    Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                        .expect("content type");
                let _ = request.respond(
                    Response::from_string(response.body)
                        .with_status_code(response.status)
                        .with_header(content_type),
                );
            }
        });
        Self {
            base,
            port,
            server,
            records,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Vec<Recorded> {
        if let Some(thread) = self.thread.take() {
            thread.join().expect("mock thread");
        }
        self.records.lock().expect("records").clone()
    }
}

impl Drop for MockApi {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn header(request: &tiny_http::Request, name: &'static str) -> Option<String> {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv(name))
        .map(|header| header.value.as_str().to_string())
}

fn test_token() -> Token {
    let home = tempfile::tempdir().expect("token home");
    Token::load_or_create(home.path()).expect("token")
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "tests pass json! literals directly to the request helper"
)]
fn request(id: u64, method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })
}

fn notification(method: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": method})
}

#[allow(
    clippy::needless_pass_by_value,
    reason = "tests pass json! literals directly to the call helper"
)]
fn call(id: u64, name: &str, arguments: Value) -> Value {
    request(
        id,
        "tools/call",
        json!({"name": name, "arguments": arguments}),
    )
}

fn call_without_arguments(id: u64, name: &str) -> Value {
    request(id, "tools/call", json!({"name": name}))
}

fn tool_definition(response: &Value, name: &str) -> Value {
    response
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools array")
        .iter()
        .find(|tool| tool.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("tool {name} is advertised"))
        .clone()
}

fn serve_input(allow_review_actions: bool, base: &str, token: &Token, input: &str) -> Vec<Value> {
    let registry = ToolRegistry::new(ApiClient::new(base, token.clone()), allow_review_actions);
    let server = McpServer::new(registry);
    let mut output = Vec::new();
    server
        .serve(input.as_bytes(), &mut output)
        .expect("serve stdio");
    String::from_utf8(output)
        .expect("utf-8 output")
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC line"))
        .collect()
}

fn serve_lines(
    allow_review_actions: bool,
    base: &str,
    token: &Token,
    lines: &[Value],
) -> Vec<Value> {
    let mut input = String::new();
    for line in lines {
        input.push_str(&line.to_string());
        input.push('\n');
    }
    serve_input(allow_review_actions, base, token, &input)
}

fn tool_names(result: &Value) -> Vec<String> {
    let mut names = result
        .pointer("/result/tools")
        .and_then(Value::as_array)
        .expect("tools array")
        .iter()
        .map(|tool| {
            tool.get("name")
                .and_then(Value::as_str)
                .expect("tool name")
                .to_string()
        })
        .collect::<Vec<_>>();
    names.sort();
    names
}

fn text_content(response: &Value) -> &str {
    response
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("text content")
}

fn json_content(response: &Value) -> Value {
    serde_json::from_str(text_content(response)).expect("JSON tool content")
}

fn assert_bearer(record: &Recorded, token: &Token) {
    assert_eq!(
        record.authorization.as_deref(),
        Some(format!("Bearer {}", token.expose()).as_str())
    );
}

#[test]
fn initialize_and_notifications_use_the_mcp_handshake() {
    let token = test_token();
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[
            request(
                1,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "test", "version": "0"},
                }),
            ),
            notification("notifications/initialized"),
            request(2, "tools/list", json!({})),
        ],
    );

    assert_eq!(responses.len(), 2, "the notification has no response");
    let initialize = &responses[0];
    assert_eq!(initialize["jsonrpc"], "2.0");
    assert_eq!(initialize["id"], 1);
    assert_eq!(
        initialize.pointer("/result/protocolVersion"),
        Some(&json!("2024-11-05"))
    );
    assert_eq!(
        initialize.pointer("/result/serverInfo/name"),
        Some(&json!("lestuds-mcp"))
    );
    assert_eq!(
        initialize.pointer("/result/serverInfo/version"),
        Some(&json!(env!("CARGO_PKG_VERSION")))
    );
    assert!(initialize
        .pointer("/result/capabilities/tools")
        .is_some_and(Value::is_object));
    assert_eq!(responses[1]["id"], 2);
}

#[test]
fn default_tools_are_the_exact_read_and_propose_set() {
    let token = test_token();
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[request(1, "tools/list", json!({}))],
    );

    assert_eq!(tool_names(&responses[0]), DEFAULT_TOOLS);
}

#[test]
fn allow_review_actions_adds_the_three_opt_in_tools() {
    let token = test_token();
    let responses = serve_lines(
        true,
        "http://127.0.0.1:1",
        &token,
        &[request(1, "tools/list", json!({}))],
    );

    let mut expected = DEFAULT_TOOLS
        .iter()
        .chain(REVIEW_TOOLS.iter())
        .copied()
        .collect::<Vec<_>>();
    expected.sort_unstable();
    assert_eq!(tool_names(&responses[0]), expected);
}

#[test]
fn serve_home_reads_allow_review_actions_from_config() {
    let home = tempfile::tempdir().expect("home");
    Token::load_or_create(home.path()).expect("token");
    let config = Config {
        allow_review_actions: true,
        ..Config::default()
    };
    config.save(home.path()).expect("config");

    let mut input = String::new();
    input.push_str(&request(1, "tools/list", json!({})).to_string());
    input.push('\n');
    let mut output = Vec::new();
    lestuds_mcp::serve_home_with(home.path(), input.as_bytes(), &mut output).expect("serve");
    let responses = String::from_utf8(output)
        .expect("utf-8 output")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON-RPC line"))
        .collect::<Vec<_>>();

    assert_eq!(responses.len(), 1);
    let mut expected = DEFAULT_TOOLS
        .iter()
        .chain(REVIEW_TOOLS.iter())
        .copied()
        .collect::<Vec<_>>();
    expected.sort_unstable();
    assert_eq!(tool_names(&responses[0]), expected);
}

#[test]
fn list_sections_gets_sections_with_bearer_auth() {
    let token = test_token();
    let mock = MockApi::start(vec![MockResponse::json(
        200,
        json!([{"id": "section-1", "name": "AI"}]),
    )]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(1, "list_sections", json!({}))],
    );
    let records = mock.finish();

    assert_eq!(responses[0]["result"]["isError"], false);
    assert_eq!(
        json_content(&responses[0]),
        json!([{"id": "section-1", "name": "AI"}])
    );
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].method, "GET");
    assert_eq!(records[0].url, "/api/v1/sections");
    assert_bearer(&records[0], &token);
    assert!(!responses[0].to_string().contains(token.expose()));
}

#[test]
fn add_item_posts_capture_fields_and_returns_text_content() {
    let token = test_token();
    let stored = json!({"id": "item-1", "title": "Rust ownership", "state": "queued"});
    let mock = MockApi::start(vec![MockResponse::json(201, stored.clone())]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(
            1,
            "add_item",
            json!({
                "url": "https://example.com/rust",
                "title": "Rust ownership",
                "medium": "article",
                "est_minutes": 9,
                "section_name": "AI",
            }),
        )],
    );
    let records = mock.finish();

    assert_eq!(responses[0]["result"]["isError"], false);
    assert_eq!(json_content(&responses[0]), stored);
    assert_eq!(records[0].method, "POST");
    assert_eq!(records[0].url, "/api/v1/items");
    assert_bearer(&records[0], &token);
    assert_eq!(records[0].content_type.as_deref(), Some("application/json"));
    assert_eq!(
        serde_json::from_str::<Value>(&records[0].body).expect("request body"),
        json!({
            "url": "https://example.com/rust",
            "title": "Rust ownership",
            "medium": "article",
            "est_minutes": 9,
            "section_name": "AI",
        })
    );
}

#[test]
fn search_items_gets_the_query_and_limit() {
    let token = test_token();
    let mock = MockApi::start(vec![MockResponse::json(
        200,
        json!({"items": [{"item": {"id": "item-1"}, "snippet": "rust", "score": 1.0}], "next": null}),
    )]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(
            1,
            "search_items",
            json!({"query": "rust", "limit": 7}),
        )],
    );
    let records = mock.finish();

    assert_eq!(responses[0]["result"]["isError"], false);
    assert_eq!(records[0].method, "GET");
    assert_eq!(records[0].url, "/api/v1/items?q=rust&limit=7");
    assert_bearer(&records[0], &token);
}

#[test]
fn get_item_content_gets_the_content_route() {
    let token = test_token();
    let content = json!({"html": "<p>hi</p>", "text": "hi", "word_count": 1});
    let mock = MockApi::start(vec![MockResponse::json(200, content.clone())]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(1, "get_item_content", json!({"item_id": "abc123"}))],
    );
    let records = mock.finish();

    assert_eq!(json_content(&responses[0]), content);
    assert_eq!(records[0].method, "GET");
    assert_eq!(records[0].url, "/api/v1/items/abc123/content");
    assert_bearer(&records[0], &token);
}

#[test]
fn submit_suggestions_posts_a_run_batch_and_an_ad_hoc_section_batch() {
    let token = test_token();
    let item = json!({
        "url": "https://example.com/new",
        "title": "New",
        "medium": "article",
        "rationale": "Worth reading",
    });
    let mock = MockApi::start(vec![
        MockResponse::json(201, json!({"items": []})),
        MockResponse::json(201, json!({"items": []})),
    ]);
    let run_id = "11111111-1111-4111-8111-111111111111";
    let section_id = "22222222-2222-4222-8222-222222222222";

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[
            call(
                1,
                "submit_suggestions",
                json!({"run_id": run_id, "items": [item]}),
            ),
            call(
                2,
                "submit_suggestions",
                json!({"section_id": section_id, "items": [item]}),
            ),
        ],
    );
    let records = mock.finish();

    assert_eq!(responses.len(), 2);
    assert_eq!(records[0].method, "POST");
    assert_eq!(records[0].url, "/api/v1/suggestions");
    assert_bearer(&records[0], &token);
    assert_eq!(
        serde_json::from_str::<Value>(&records[0].body).expect("first body"),
        json!({"run_id": run_id, "items": [item]})
    );
    assert_eq!(
        serde_json::from_str::<Value>(&records[1].body).expect("second body"),
        json!({"section_id": section_id, "items": [item]})
    );
}

#[test]
fn submit_audit_posts_verdicts_for_a_run() {
    let token = test_token();
    let mock = MockApi::start(vec![MockResponse::json(
        201,
        json!({"items": [{"id": "verdict-1"}]}),
    )]);
    let run_id = "11111111-1111-4111-8111-111111111111";
    let verdict = json!({
        "item_id": "33333333-3333-4333-8333-333333333333",
        "grade": "dated",
        "reason": "The field moved on",
        "proposed_action": "archive",
    });

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(
            1,
            "submit_audit",
            json!({"run_id": run_id, "verdicts": [verdict]}),
        )],
    );
    let records = mock.finish();

    assert_eq!(
        json_content(&responses[0]),
        json!({"items": [{"id": "verdict-1"}]})
    );
    assert_eq!(records[0].method, "POST");
    assert_eq!(records[0].url, "/api/v1/audits");
    assert_bearer(&records[0], &token);
    assert_eq!(
        serde_json::from_str::<Value>(&records[0].body).expect("audit body"),
        json!({"run_id": run_id, "verdicts": [verdict]})
    );
}

#[test]
fn list_review_queue_gets_pending_reviews() {
    let token = test_token();
    let queue = json!({"suggestions": [], "verdicts": []});
    let mock = MockApi::start(vec![MockResponse::json(200, queue.clone())]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(1, "list_review_queue", json!({}))],
    );
    let records = mock.finish();

    assert_eq!(json_content(&responses[0]), queue);
    assert_eq!(records[0].method, "GET");
    assert_eq!(records[0].url, "/api/v1/reviews");
    assert_bearer(&records[0], &token);
}

#[test]
fn review_action_tools_post_the_expected_requests_when_enabled() {
    let token = test_token();
    let mock = MockApi::start(vec![
        MockResponse::json(200, json!({"item_id": "item-1"})),
        MockResponse::json(200, json!({"item_id": null})),
        MockResponse::empty(204),
    ]);

    let suggestion_id = "44444444-4444-4444-8444-444444444444";
    let verdict_id = "55555555-5555-4555-8555-555555555555";
    let responses = serve_lines(
        true,
        &mock.base,
        &token,
        &[
            call(
                1,
                "accept_suggestion",
                json!({"suggestion_id": suggestion_id}),
            ),
            call(
                2,
                "accept_verdict",
                json!({"verdict_id": verdict_id, "confirm": true}),
            ),
            call(3, "dismiss_verdict", json!({"verdict_id": verdict_id})),
        ],
    );
    let records = mock.finish();

    assert_eq!(responses.len(), 3);
    assert_eq!(records[0].method, "POST");
    assert_eq!(
        records[0].url,
        format!("/api/v1/suggestions/{suggestion_id}/accept")
    );
    assert_eq!(records[1].method, "POST");
    assert_eq!(
        records[1].url,
        format!("/api/v1/verdicts/{verdict_id}/accept")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&records[1].body).expect("accept body"),
        json!({"confirm": true})
    );
    assert_eq!(records[2].method, "POST");
    assert_eq!(
        records[2].url,
        format!("/api/v1/verdicts/{verdict_id}/dismiss")
    );
    assert_bearer(&records[0], &token);
    assert_bearer(&records[1], &token);
    assert_bearer(&records[2], &token);
}

#[test]
fn malformed_json_rpc_is_a_parse_error_and_the_server_continues() {
    let token = test_token();
    let input = format!("not json\n{}\n", request(2, "ping", json!({})));

    let responses = serve_input(false, "http://127.0.0.1:1", &token, &input);

    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["jsonrpc"], "2.0");
    assert!(responses[0]["id"].is_null());
    assert_eq!(responses[0].pointer("/error/code"), Some(&json!(-32700)));
    assert_eq!(
        responses[0].pointer("/error/message"),
        Some(&json!("Parse error"))
    );
    assert_eq!(responses[1]["id"], 2);
    assert!(responses[1].pointer("/error").is_none());
}

#[test]
fn unknown_methods_and_invalid_arguments_are_json_rpc_errors() {
    let token = test_token();
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[
            request(1, "resources/list", json!({})),
            call(2, "not_a_tool", json!({})),
            call(3, "search_items", json!({})),
            json!({"jsonrpc": "1.0", "id": 4, "method": "ping"}),
        ],
    );

    assert_eq!(responses.len(), 4);
    assert_eq!(responses[0].pointer("/error/code"), Some(&json!(-32601)));
    assert_eq!(responses[1].pointer("/error/code"), Some(&json!(-32602)));
    assert_eq!(responses[2].pointer("/error/code"), Some(&json!(-32602)));
    assert_eq!(responses[3].pointer("/error/code"), Some(&json!(-32600)));
    assert_eq!(responses[3]["id"], 4);
}

#[test]
fn api_errors_become_tool_errors_and_never_leak_the_token() {
    let token = test_token();
    let mock = MockApi::start(vec![MockResponse::json(
        409,
        json!({
            "error": {
                "code": "duplicate",
                "message": "an item with this URL already exists",
                "details": {"existing_item_id": "item-1"},
            }
        }),
    )]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[call(
            1,
            "add_item",
            json!({"url": "https://example.com/dupe", "title": "Dupe"}),
        )],
    );
    let records = mock.finish();
    let response_text = responses[0].to_string();

    assert_eq!(responses[0]["result"]["isError"], true);
    let message = text_content(&responses[0]);
    assert!(message.contains("409"), "status missing from {message}");
    assert!(message.contains("duplicate"), "code missing from {message}");
    assert!(
        message.contains("already exists"),
        "message missing from {message}"
    );
    assert!(!response_text.contains(token.expose()));
    assert!(!records[0].body.contains(token.expose()));

    let unreachable = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[call(1, "list_sections", json!({}))],
    );
    assert_eq!(unreachable[0]["result"]["isError"], true);
    assert!(text_content(&unreachable[0]).contains("unreachable"));
    assert!(!unreachable[0].to_string().contains(token.expose()));
}

#[test]
fn binary_reads_config_and_token_from_the_lestuds_home() {
    let mock = MockApi::start(vec![MockResponse::json(
        200,
        json!([{"id": "section-1", "name": "AI"}]),
    )]);
    let home = tempfile::tempdir().expect("home");
    let token = Token::load_or_create(home.path()).expect("token");
    let config = Config {
        port: mock.port,
        ..Config::default()
    };
    config.save(home.path()).expect("config");

    let mut child = Command::new(env!("CARGO_BIN_EXE_lestuds-mcp"))
        .env("LESTUDS_HOME", home.path())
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
        writeln!(
            stdin,
            "{}",
            request(
                1,
                "initialize",
                json!({
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "test", "version": "0"},
                })
            )
        )
        .expect("initialize line");
        writeln!(stdin, "{}", call(2, "list_sections", json!({}))).expect("call line");
    }
    drop(child.stdin.take());

    let output = child.wait_with_output().expect("binary output");
    assert!(
        output.status.success(),
        "server exited with {}",
        output.status
    );
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    let responses = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON-RPC line"))
        .collect::<Vec<_>>();
    let stderr = String::from_utf8(output.stderr).expect("utf-8 stderr");
    let records = mock.finish();

    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(
        json_content(&responses[1]),
        json!([{"id": "section-1", "name": "AI"}])
    );
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].url, "/api/v1/sections");
    assert_bearer(&records[0], &token);
    assert!(!stdout.contains(token.expose()));
    assert!(!stderr.contains(token.expose()));
}

#[test]
fn tools_call_defaults_absent_or_null_arguments_to_an_empty_object() {
    let token = test_token();
    let queue = json!({"suggestions": [], "verdicts": []});
    let sections = json!([{"id": "section-1", "name": "AI"}]);
    let mock = MockApi::start(vec![
        MockResponse::json(200, queue.clone()),
        MockResponse::json(200, sections.clone()),
    ]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[
            call_without_arguments(1, "list_review_queue"),
            request(
                2,
                "tools/call",
                json!({"name": "list_sections", "arguments": null}),
            ),
        ],
    );
    let records = mock.finish();

    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["result"]["isError"], false);
    assert_eq!(responses[1]["result"]["isError"], false);
    assert_eq!(json_content(&responses[0]), queue);
    assert_eq!(json_content(&responses[1]), sections);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].url, "/api/v1/reviews");
    assert_eq!(records[1].url, "/api/v1/sections");
}

#[test]
fn review_actions_are_refused_at_call_time_when_the_flag_is_off() {
    let token = test_token();
    let suggestion_id = "44444444-4444-4444-8444-444444444444";
    let verdict_id = "55555555-5555-4555-8555-555555555555";
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[
            call(
                1,
                "accept_suggestion",
                json!({"suggestion_id": suggestion_id}),
            ),
            call(2, "accept_verdict", json!({"verdict_id": verdict_id})),
            call(3, "dismiss_verdict", json!({"verdict_id": verdict_id})),
        ],
    );

    assert_eq!(responses.len(), 3);
    for response in &responses {
        assert!(
            response.pointer("/result").is_none(),
            "a disabled tool must not produce a tool result: {response}"
        );
        assert_eq!(response.pointer("/error/code"), Some(&json!(-32602)));
        let message = response
            .pointer("/error/message")
            .and_then(Value::as_str)
            .expect("error message");
        assert!(message.contains("unknown tool"), "message was {message}");
    }
}

#[test]
fn default_config_advertises_exactly_seven_tools() {
    let home = tempfile::tempdir().expect("home");
    Token::load_or_create(home.path()).expect("token");
    Config::default().save(home.path()).expect("config");

    let mut input = String::new();
    input.push_str(&request(1, "tools/list", json!({})).to_string());
    input.push('\n');
    let mut output = Vec::new();
    lestuds_mcp::serve_home_with(home.path(), input.as_bytes(), &mut output).expect("serve");
    let responses = String::from_utf8(output)
        .expect("utf-8 output")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON-RPC line"))
        .collect::<Vec<_>>();

    assert_eq!(responses.len(), 1);
    let names = tool_names(&responses[0]);
    assert_eq!(names.len(), 7);
    assert_eq!(names, DEFAULT_TOOLS);
}

#[test]
fn submit_audit_schema_declares_type_required_fields_and_enums() {
    let token = test_token();
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[request(1, "tools/list", json!({}))],
    );
    let tool = tool_definition(&responses[0], "submit_audit");
    let schema = &tool["inputSchema"];

    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["required"], json!(["run_id", "verdicts"]));
    assert_eq!(schema["properties"]["run_id"]["format"], "uuid");
    let verdicts = &schema["properties"]["verdicts"];
    assert_eq!(verdicts["type"], "array");
    assert_eq!(verdicts["maxItems"], json!(lestuds_store::VERDICTS_PER_RUN));
    let verdict = &verdicts["items"];
    assert_eq!(verdict["properties"]["item_id"]["format"], "uuid");
    assert_eq!(
        verdict["required"],
        json!(["item_id", "grade", "reason", "proposed_action"])
    );
    assert_eq!(
        verdict["properties"]["grade"]["enum"],
        json!(["fresh", "dated", "superseded", "broken"])
    );
    assert_eq!(
        verdict["properties"]["proposed_action"]["enum"],
        json!(["none", "archive", "delete", "replace"])
    );
    assert_eq!(verdict["then"]["required"], json!(["replacement_url"]));
}

#[test]
fn proposal_and_review_schemas_declare_caps_and_uuid_formats() {
    let token = test_token();
    let responses = serve_lines(
        true,
        "http://127.0.0.1:1",
        &token,
        &[request(1, "tools/list", json!({}))],
    );
    let schema = &tool_definition(&responses[0], "submit_suggestions")["inputSchema"];
    assert_eq!(
        schema["properties"]["items"]["maxItems"],
        json!(lestuds_store::SUGGESTIONS_PER_RUN)
    );
    assert_eq!(schema["properties"]["run_id"]["format"], "uuid");
    assert_eq!(schema["properties"]["section_id"]["format"], "uuid");

    for (tool, field) in [
        ("accept_suggestion", "suggestion_id"),
        ("accept_verdict", "verdict_id"),
        ("dismiss_verdict", "verdict_id"),
    ] {
        let schema = &tool_definition(&responses[0], tool)["inputSchema"];
        assert_eq!(
            schema["properties"][field]["format"], "uuid",
            "{tool}.{field}"
        );
    }
}

#[test]
fn optional_fields_accept_explicit_null_and_are_omitted() {
    let token = test_token();
    let stored = json!({"id": "item-1", "title": "Rust ownership", "state": "queued"});
    let search = json!({"items": [], "next": null});
    let queue = json!({"suggestions": [], "verdicts": []});
    let mock = MockApi::start(vec![
        MockResponse::json(201, stored.clone()),
        MockResponse::json(200, search.clone()),
        MockResponse::json(200, queue.clone()),
    ]);

    let responses = serve_lines(
        false,
        &mock.base,
        &token,
        &[
            call(
                1,
                "add_item",
                json!({
                    "url": "https://example.com/rust",
                    "title": null,
                    "byline": null,
                    "site": null,
                    "medium": null,
                    "est_minutes": null,
                    "total_minutes": null,
                    "section_id": null,
                    "section_name": null,
                }),
            ),
            call(2, "search_items", json!({"query": "rust", "limit": null})),
            call(3, "list_review_queue", json!({"status": null})),
        ],
    );
    let records = mock.finish();

    assert_eq!(json_content(&responses[0]), stored);
    assert_eq!(json_content(&responses[1]), search);
    assert_eq!(json_content(&responses[2]), queue);
    assert_eq!(records[0].url, "/api/v1/items");
    assert_eq!(
        serde_json::from_str::<Value>(&records[0].body).expect("body"),
        json!({"url": "https://example.com/rust"})
    );
    assert_eq!(records[1].url, "/api/v1/items?q=rust");
    assert_eq!(records[2].url, "/api/v1/reviews");
}

#[test]
fn uuid_only_identifiers_must_be_canonical_uuids() {
    let token = test_token();
    let item = json!({
        "url": "https://example.com/new",
        "title": "New",
        "medium": "article",
        "rationale": "Worth reading",
    });
    let responses = serve_lines(
        true,
        "http://127.0.0.1:1",
        &token,
        &[
            call(
                1,
                "submit_suggestions",
                json!({"section_id": "section-1", "items": [item]}),
            ),
            call(2, "accept_verdict", json!({"verdict_id": "verdict-1"})),
            call(
                3,
                "submit_audit",
                json!({
                    "run_id": "11111111-1111-4111-8111-111111111111",
                    "verdicts": [{
                        "item_id": "item-1",
                        "grade": "dated",
                        "reason": "Moved on",
                        "proposed_action": "archive",
                    }],
                }),
            ),
        ],
    );

    assert_eq!(responses.len(), 3);
    for (response, field) in responses
        .iter()
        .zip(["section_id", "verdict_id", "item_id"])
    {
        assert_eq!(response.pointer("/error/code"), Some(&json!(-32602)));
        let message = response
            .pointer("/error/message")
            .and_then(Value::as_str)
            .expect("error message");
        assert!(
            message.contains(field) && message.contains("UUID"),
            "expected a UUID error for {field}, got {message}"
        );
    }
}

#[test]
fn unknown_top_level_fields_are_rejected() {
    let token = test_token();
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[
            call(1, "list_sections", json!({"extra": true})),
            call(
                2,
                "add_item",
                json!({"url": "https://example.com", "bogus": 1}),
            ),
        ],
    );

    assert_eq!(responses.len(), 2);
    for response in &responses {
        assert_eq!(response.pointer("/error/code"), Some(&json!(-32602)));
        let message = response
            .pointer("/error/message")
            .and_then(Value::as_str)
            .expect("error message");
        assert!(message.contains("unknown field"), "message was {message}");
    }
}

#[test]
fn non_scalar_json_rpc_ids_are_invalid_requests() {
    let token = test_token();
    let input = format!(
        "{}\n{}\n",
        json!({"jsonrpc": "2.0", "id": {"nested": 1}, "method": "ping"}),
        json!({"jsonrpc": "2.0", "id": [1], "method": "ping"}),
    );
    let responses = serve_input(false, "http://127.0.0.1:1", &token, &input);

    assert_eq!(responses.len(), 2);
    for response in &responses {
        assert_eq!(response.pointer("/error/code"), Some(&json!(-32600)));
        assert_eq!(response["id"], Value::Null);
    }
}

#[test]
fn invalid_notifications_never_earn_a_response() {
    let token = test_token();
    let input = format!(
        "{}\n{}\n{}\n{}\n",
        json!({"jsonrpc": "1.0", "method": "ping"}),
        json!({"jsonrpc": "2.0"}),
        json!({"jsonrpc": "2.0", "method": 42}),
        request(9, "ping", json!({})),
    );
    let responses = serve_input(false, "http://127.0.0.1:1", &token, &input);

    assert_eq!(responses.len(), 1);
    assert_eq!(responses[0]["id"], 9);
    assert!(responses[0].pointer("/error").is_none());
}

#[test]
fn batches_are_answered_as_a_single_array() {
    let token = test_token();
    let responses = serve_lines(
        false,
        "http://127.0.0.1:1",
        &token,
        &[
            json!([
                request(1, "ping", json!({})),
                request(2, "tools/list", json!({})),
                notification("notifications/initialized"),
            ]),
            json!([]),
            json!([notification("notifications/initialized")]),
        ],
    );

    assert_eq!(responses.len(), 2, "notification-only batches stay silent");
    let batch = responses[0].as_array().expect("batch response array");
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0]["id"], 1);
    assert_eq!(batch[1]["id"], 2);
    assert_eq!(responses[1].pointer("/error/code"), Some(&json!(-32600)));
}
