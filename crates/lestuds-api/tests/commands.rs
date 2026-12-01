//! Contract tests for configured section commands: triggering runs, environment,
//! bounded logs, timeouts, direct argv and concurrent-trigger guards.
//!
//! The fixture is a Python 3 script so the command can talk back to the live
//! loopback API with the token the executor placed in its environment.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};

use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode};
use lestuds_core::{Clock, SectionId, SectionKind, SystemClock, UuidGen};
use lestuds_store::{
    config::{CommandSpec, Config, Token},
    RunKind, Store,
};
use serde_json::Value;
use tokio::sync::{broadcast, RwLock};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

const FIXTURE: &str = r#"
import json
import os
import sys
import time
import urllib.request

EXPECTED_KEYS = {
    "LESTUDS_API_URL",
    "LESTUDS_TOKEN",
    "LESTUDS_RUN_ID",
    "LESTUDS_SECTION",
    "LESTUDS_SECTION_KIND",
}


def fail(message):
    print("fixture-error: " + message, flush=True)
    sys.exit(9)


mode = sys.argv[1]
missing = sorted(EXPECTED_KEYS - set(os.environ))
if missing:
    fail("missing env " + ",".join(missing))
lestuds_keys = sorted(key for key in os.environ if key.startswith("LESTUDS_"))
print("lestuds-keys=" + ",".join(lestuds_keys), flush=True)
if set(lestuds_keys) != EXPECTED_KEYS:
    fail("unexpected LESTUDS_ env " + ",".join(lestuds_keys))
leaked = sorted(
    {"HOME", "PATH", "SHELL", "SSH_AUTH_SOCK", "USER"} & set(os.environ)
)
if leaked:
    fail("inherited env " + ",".join(leaked))

api_url = os.environ["LESTUDS_API_URL"]
token = os.environ["LESTUDS_TOKEN"]
run_id = os.environ["LESTUDS_RUN_ID"]
section = os.environ["LESTUDS_SECTION"]
kind = os.environ["LESTUDS_SECTION_KIND"]
print("run=" + run_id, flush=True)

def post(path, payload):
    body = json.dumps(payload).encode("utf-8")
    request = urllib.request.Request(
        api_url + path,
        data=body,
        headers={
            "Authorization": "Bearer " + token,
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=5) as response:
            return json.load(response)
    except Exception as error:  # noqa: BLE001 - fixture reports any failure
        fail("post %s failed: %s" % (path, error))


def suggestion_payload():
    return {
        "run_id": run_id,
        "items": [{
            "url": "https://example.com/fixture",
            "title": "Fixture suggestion",
            "medium": "article",
            "rationale": "fixture command",
        }],
    }


if mode == "success":
    expected = sys.argv[2:]
    actual = [api_url, token, section, kind]
    if actual != expected:
        fail("env mismatch actual=%r expected=%r" % (actual, expected))
    payload = post("/api/v1/suggestions", suggestion_payload())
    print("posted=" + str(len(payload["items"])), flush=True)
elif mode == "post-then-fail":
    payload = post("/api/v1/suggestions", suggestion_payload())
    print("posted=" + str(len(payload["items"])), flush=True)
    print("boom", flush=True)
    sys.exit(7)
elif mode == "audit":
    item_id = sys.argv[2]
    payload = post("/api/v1/audits", {
        "run_id": run_id,
        "verdicts": [{
            "item_id": item_id,
            "grade": "dated",
            "reason": "fixture audit",
            "proposed_action": "none",
        }],
    })
    print("posted=" + str(len(payload["items"])), flush=True)
elif mode == "wait":
    ready = sys.argv[2]
    release = sys.argv[3]
    exited = sys.argv[4]
    open(ready, "w").close()
    while not os.path.exists(release):
        time.sleep(0.02)
    print("late", flush=True)
    open(exited, "w").close()
elif mode == "sleep":
    time.sleep(float(sys.argv[2]))
    print("slept", flush=True)
elif mode == "echo-token":
    print("stdout-token=" + token, flush=True)
    print("stderr-token=" + token, file=sys.stderr, flush=True)
elif mode == "fail":
    print("boom", flush=True)
    sys.exit(7)
else:
    fail("unknown mode " + mode)
"#;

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

fn api_config(home: &Path, command_timeout: Duration) -> (ApiConfig, String) {
    let config = Config::load(home).expect("config");
    let token = Token::load_or_create(home).expect("token");
    let exposed = token.expose().to_string();

    let mut store = Store::open(&home.join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let (events, _receiver) = broadcast::channel(64);

    let api = ApiConfig {
        home: home.to_path_buf(),
        store: Arc::new(store),
        port: 0,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(config)),
        config_lock: Arc::new(tokio::sync::Mutex::new(())),
        events,
        extraction_gate: lestuds_api::ExtractionGate::default(),
        extraction_trigger: Arc::new(tokio::sync::Notify::new()),
        mode: ApiMode::Desktop,
        pairing: None,
        command_timeout,
        canonical_port: None,
    };
    (api, exposed)
}

fn start_api(command_timeout: Duration) -> (tempfile::TempDir, ApiHandle, String) {
    let home = tempfile::tempdir().expect("tempdir");
    let (config, token) = api_config(home.path(), command_timeout);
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

fn create_section(handle: &ApiHandle, token: &str, name: &str) -> SectionId {
    let (status, body) = post_json(
        handle,
        token,
        "/api/v1/sections",
        &serde_json::json!({ "name": name }),
    );
    assert_eq!(status, 201, "create section {name}");
    body["id"]
        .as_str()
        .expect("section id")
        .parse()
        .expect("uuid")
}

fn capture(handle: &ApiHandle, token: &str, section: SectionId, url: &str, title: &str) -> String {
    let (status, body) = post_json(
        handle,
        token,
        "/api/v1/items",
        &serde_json::json!({
            "url": url,
            "title": title,
            "section_id": section.to_string(),
        }),
    );
    assert_eq!(status, 201, "capture {url}");
    body["id"].as_str().expect("item id").to_string()
}

fn configure(handle: &ApiHandle, section: SectionId, refresh: &[String], audit: &[String]) {
    let mut config = handle.config.blocking_write();
    config.section_commands.insert(
        section.to_string(),
        CommandSpec {
            refresh: refresh.to_vec(),
            audit: audit.to_vec(),
        },
    );
}

fn python3() -> String {
    // Prefer the system interpreter over version-manager shims: the command runs
    // with a cleared environment, so a shim that needs PATH/asdf would fail.
    let system = Path::new("/usr/bin/python3");
    if system.is_file() {
        return system.to_string_lossy().into_owned();
    }
    let path = std::env::var_os("PATH").expect("PATH for test discovery");
    for directory in std::env::split_paths(&path) {
        let candidate = directory.join("python3");
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }
    panic!("python3 is required for command fixtures");
}

fn fixture(home: &Path) -> PathBuf {
    let path = home.join("command_fixture.py");
    fs::write(&path, FIXTURE).expect("write fixture");
    path
}

fn string(value: impl Into<String>) -> String {
    value.into()
}

fn run_body(kind: &str, section: SectionId) -> Value {
    serde_json::json!({ "kind": kind, "section_id": section.to_string() })
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind a free port");
    listener.local_addr().expect("local addr").port()
}

fn wait_for_file(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {}",
            path.display()
        );
        sleep(Duration::from_millis(10));
    }
}

fn wait_terminal(handle: &ApiHandle, token: &str, run_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (status, run) = get(handle, token, &format!("/api/v1/runs/{run_id}"));
        assert_eq!(status, 200, "read run");
        if run["status"] != "running" {
            return run;
        }
        assert!(Instant::now() < deadline, "run did not finish: {run}");
        sleep(Duration::from_millis(25));
    }
}

#[test]
fn refresh_command_posts_suggestions_with_the_documented_environment() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    let expected_url = base(&handle);
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("success"),
            expected_url,
            token.clone(),
            string("Reading"),
            string("evergreen"),
        ],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202, "trigger refresh run");
    assert_eq!(run["status"], "running");
    assert_eq!(run["kind"], "refresh");
    let run_id = run["id"].as_str().expect("run id").to_string();

    let finished = wait_terminal(&handle, &token, &run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    assert_eq!(finished["proposal_count"], 1, "{finished}");
    let log = finished["log_excerpt"].as_str().expect("log excerpt");
    assert!(log.contains(&format!("run={run_id}")), "{log}");
    assert!(
        log.contains(
            "lestuds-keys=LESTUDS_API_URL,LESTUDS_RUN_ID,LESTUDS_SECTION,\
             LESTUDS_SECTION_KIND,LESTUDS_TOKEN"
        ),
        "{log}"
    );
    assert!(log.contains("posted=1"), "{log}");

    let (status, suggestions) = get(
        &handle,
        &token,
        &format!("/api/v1/suggestions?run={run_id}"),
    );
    assert_eq!(status, 200);
    let suggestions = suggestions.as_array().expect("suggestions");
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0]["title"], "Fixture suggestion");
}

#[test]
fn command_output_redacts_the_live_token_before_storage() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("echo-token"),
        ],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202, "{run}");
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    let log = finished["log_excerpt"].as_str().expect("log excerpt");
    assert!(
        !log.contains(&token),
        "the live bearer token must never be stored in a run log: {log}"
    );
    assert!(log.contains("stdout-token=[redacted]"), "{log}");
    assert!(log.contains("stderr-token=[redacted]"), "{log}");
}

#[test]
fn a_bare_command_name_is_resolved_through_path() {
    let (_home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    configure(&handle, section, &[string("true")], &[]);

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202, "{run}");
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
}

#[test]
fn a_relative_command_path_is_rejected_at_trigger() {
    let (_home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    configure(&handle, section, &[string("./script")], &[]);

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "invalid_command");
    assert_eq!(
        get(&handle, &token, "/api/v1/runs").1,
        serde_json::json!([])
    );
}

#[test]
fn an_empty_executable_is_rejected_at_trigger() {
    let (_home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    configure(&handle, section, &[String::new()], &[]);

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "invalid_command");
    assert_eq!(
        get(&handle, &token, "/api/v1/runs").1,
        serde_json::json!([])
    );
}

#[test]
fn an_audit_command_posts_verdicts_and_records_their_count() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let item_id = capture(
        &handle,
        &token,
        section,
        "https://example.com/audit-fixture",
        "Audit fixture",
    );
    let script = fixture(home.path());
    configure(
        &handle,
        section,
        &[],
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("audit"),
            item_id,
        ],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        &format!("/api/v1/sections/{section}/audit"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    assert_eq!(finished["proposal_count"], 1, "{finished}");

    let (status, verdicts) = get(
        &handle,
        &token,
        &format!("/api/v1/verdicts?section={section}"),
    );
    assert_eq!(status, 200);
    assert_eq!(verdicts.as_array().expect("verdicts").len(), 1);
}

#[test]
fn a_failed_command_keeps_the_proposals_it_posted() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("post-then-fail"),
        ],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "failed", "{finished}");
    assert_eq!(finished["proposal_count"], 1, "{finished}");

    let (_, suggestions) = get(
        &handle,
        &token,
        &format!("/api/v1/suggestions?run={run_id}"),
    );
    assert_eq!(suggestions.as_array().expect("suggestions").len(), 1);
}

#[test]
fn section_refresh_and_audit_endpoints_trigger_their_configured_commands() {
    let (_home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    configure(
        &handle,
        section,
        &[string("/bin/echo"), string("refresh-ran")],
        &[string("/bin/echo"), string("audit-ran")],
    );

    let (status, refresh) = post_json(
        &handle,
        &token,
        &format!("/api/v1/sections/{section}/refresh"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 202);
    assert_eq!(refresh["kind"], "refresh");
    let refresh_id = refresh["id"].as_str().expect("run id");
    let refresh = wait_terminal(&handle, &token, refresh_id);
    assert_eq!(refresh["status"], "finished");
    assert!(refresh["log_excerpt"]
        .as_str()
        .is_some_and(|log| log.contains("refresh-ran")));

    let (status, audit) = post_json(
        &handle,
        &token,
        &format!("/api/v1/sections/{section}/audit"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 202);
    assert_eq!(audit["kind"], "audit");
    let audit_id = audit["id"].as_str().expect("run id");
    let audit = wait_terminal(&handle, &token, audit_id);
    assert_eq!(audit["status"], "finished");
    assert!(audit["log_excerpt"]
        .as_str()
        .is_some_and(|log| log.contains("audit-ran")));
}

#[test]
fn a_timed_out_command_marks_the_run_failed() {
    let (home, handle, token) = start_api(Duration::from_millis(200));
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("sleep"),
            string("5"),
        ],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "failed", "{finished}");
    assert!(
        finished["log_excerpt"]
            .as_str()
            .is_some_and(|log| log.contains("timed out")),
        "{finished}"
    );
}

#[test]
fn a_missing_command_is_a_conflict_and_creates_no_run() {
    let (_home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "no_command");

    let (status, body) = post_json(
        &handle,
        &token,
        &format!("/api/v1/sections/{section}/refresh"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "no_command");

    let (status, body) = post_json(
        &handle,
        &token,
        &format!("/api/v1/sections/{section}/audit"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "no_command");

    assert_eq!(
        get(&handle, &token, "/api/v1/runs").1,
        serde_json::json!([])
    );
}

#[test]
fn a_second_running_run_for_the_same_section_and_kind_is_rejected() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("sleep"),
            string("5"),
        ],
        &[],
    );

    let (status, first) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    assert_eq!(first["status"], "running");

    let (status, body) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "already_running");

    let (status, body) = post_json(
        &handle,
        &token,
        &format!("/api/v1/sections/{section}/refresh"),
        &serde_json::json!({}),
    );
    assert_eq!(status, 409);
    assert_eq!(error_code(&body), "already_running");
}

#[test]
fn commands_are_direct_argv_without_shell_metacharacter_expansion() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let marker = home.path().join("shell-expanded");
    let literal = format!("literal; touch {}", marker.display());
    configure(
        &handle,
        section,
        &[string("/bin/echo"), literal.clone()],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id").to_string();
    let finished = wait_terminal(&handle, &token, &run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    assert!(
        !marker.exists(),
        "a shell must not have expanded the argument"
    );
    assert!(
        finished["log_excerpt"]
            .as_str()
            .is_some_and(|log| log.contains(&literal)),
        "{finished}"
    );
}

#[test]
fn secondary_start_preserves_fresh_runs_and_fails_stale_ones() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let section = store
        .insert_section_with_kind("Reading", SectionKind::Evergreen, &UuidGen)
        .expect("section");
    let interrupted = store
        .create_run(
            RunKind::Refresh,
            section.id,
            SystemClock.now() - time::Duration::seconds(400),
        )
        .expect("stale running run");
    let fresh = store
        .create_run(RunKind::Audit, section.id, SystemClock.now())
        .expect("fresh running run");
    let store = Arc::new(store);

    let token = Token::load_or_create(home.path()).expect("token");
    let exposed = token.expose().to_string();
    let config = Config::load(home.path()).expect("config");
    let (events, _receiver) = broadcast::channel(16);
    let handle = start(ApiConfig {
        home: home.path().to_path_buf(),
        store: Arc::clone(&store),
        port: 0,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(config)),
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

    let (status, run) = get(
        &handle,
        &exposed,
        &format!("/api/v1/runs/{}", interrupted.id),
    );
    assert_eq!(status, 200);
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(run["log_excerpt"], "interrupted");
    assert!(run["finished_at"].is_string(), "{run}");

    let (status, fresh) = get(&handle, &exposed, &format!("/api/v1/runs/{}", fresh.id));
    assert_eq!(status, 200);
    assert_eq!(fresh["status"], "running", "{fresh}");
    assert_eq!(fresh["finished_at"], Value::Null);

    configure(
        &handle,
        section.id,
        &[string("/bin/echo"), string("unblocked")],
        &[],
    );
    let (status, next) = post_json(
        &handle,
        &exposed,
        "/api/v1/runs",
        &run_body("refresh", section.id),
    );
    assert_eq!(status, 202, "reconciled run no longer blocks: {next}");
}

#[test]
fn primary_start_fails_a_fresh_running_run() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let section = store
        .insert_section_with_kind("Reading", SectionKind::Evergreen, &UuidGen)
        .expect("section");
    let fresh = store
        .create_run(RunKind::Refresh, section.id, SystemClock.now())
        .expect("fresh running run");
    let store = Arc::new(store);

    let token = Token::load_or_create(home.path()).expect("token");
    let exposed = token.expose().to_string();
    let config = Config::load(home.path()).expect("config");
    let (events, _receiver) = broadcast::channel(16);
    let port = free_port();
    let handle = start(ApiConfig {
        home: home.path().to_path_buf(),
        store: Arc::clone(&store),
        port,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(config)),
        config_lock: Arc::new(tokio::sync::Mutex::new(())),
        events,
        extraction_gate: lestuds_api::ExtractionGate::default(),
        extraction_trigger: Arc::new(tokio::sync::Notify::new()),
        mode: ApiMode::Desktop,
        pairing: None,
        command_timeout: COMMAND_TIMEOUT,
        canonical_port: Some(port),
    })
    .expect("start api");

    let (status, run) = get(&handle, &exposed, &format!("/api/v1/runs/{}", fresh.id));
    assert_eq!(status, 200);
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(run["log_excerpt"], "interrupted");

    configure(
        &handle,
        section.id,
        &[string("/bin/echo"), string("unblocked")],
        &[],
    );
    let (status, next) = post_json(
        &handle,
        &exposed,
        "/api/v1/runs",
        &run_body("refresh", section.id),
    );
    assert_eq!(status, 202, "primary start unblocks a new trigger: {next}");
}

#[test]
fn finishing_while_the_command_unwinds_leaves_it_terminal() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    let ready = home.path().join("ready");
    let release = home.path().join("release");
    let exited = home.path().join("exited");
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("wait"),
            ready.to_string_lossy().into_owned(),
            release.to_string_lossy().into_owned(),
            exited.to_string_lossy().into_owned(),
        ],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id").to_string();
    wait_for_file(&ready);

    let (status, finished) = post_json(
        &handle,
        &token,
        &format!("/api/v1/runs/{run_id}/finish"),
        &serde_json::json!({
            "status": "finished",
            "log_excerpt": "client-finished",
            "proposal_count": 0,
        }),
    );
    assert_eq!(status, 200);
    let finished_at = finished["finished_at"].clone();

    fs::write(&release, b"go").expect("release the command");
    wait_for_file(&exited);

    // Keep watching as the executor unwinds: the terminal row must never be
    // overwritten by the command's own completion.
    for _ in 0..50 {
        let (status, run) = get(&handle, &token, &format!("/api/v1/runs/{run_id}"));
        assert_eq!(status, 200);
        assert_eq!(run["status"], "finished", "{run}");
        assert_eq!(run["log_excerpt"], "client-finished", "{run}");
        assert_eq!(run["proposal_count"], 0, "{run}");
        assert_eq!(run["finished_at"], finished_at, "{run}");
        sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_spawn_error_marks_the_run_failed() {
    let (_home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    configure(
        &handle,
        section,
        &[string("/definitely/not/a/program")],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "failed", "{finished}");
    assert!(
        finished["log_excerpt"]
            .as_str()
            .is_some_and(|log| log.contains("failed to start command")),
        "{finished}"
    );
}

#[test]
fn a_nonzero_exit_marks_the_run_failed_with_its_output() {
    let (home, handle, token) = start_api(COMMAND_TIMEOUT);
    let section = create_section(&handle, &token, "Reading");
    let script = fixture(home.path());
    configure(
        &handle,
        section,
        &[
            python3(),
            script.to_string_lossy().into_owned(),
            string("fail"),
        ],
        &[],
    );

    let (status, run) = post_json(
        &handle,
        &token,
        "/api/v1/runs",
        &run_body("refresh", section),
    );
    assert_eq!(status, 202);
    let run_id = run["id"].as_str().expect("run id");
    let finished = wait_terminal(&handle, &token, run_id);
    assert_eq!(finished["status"], "failed", "{finished}");
    assert!(
        finished["log_excerpt"]
            .as_str()
            .is_some_and(|log| log.contains("boom")),
        "{finished}"
    );
}
