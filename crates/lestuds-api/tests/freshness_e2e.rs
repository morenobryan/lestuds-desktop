//! M4 freshness acceptance through the real HTTP API and a configured command.
//!
//! Each test starts the loopback API, configures a direct `argv` refresh/audit
//! command backed by the Python 3 fixture below, and drives the loop the user
//! actually sees: trigger, poll the run, read `/reviews`, then decide. The
//! fixture talks back to the live API with only the documented `LESTUDS_*`
//! environment, so these tests cover configuration, execution, posting, dedup,
//! caps, review decisions and run failure without a mock.

#![cfg(unix)]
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

use lestuds_api::{start, ApiConfig, ApiHandle, ApiMode, COMMAND_TIMEOUT};
use lestuds_core::{SectionId, SectionKind, UuidGen};
use lestuds_store::{
    config::{CommandSpec, Config, Token},
    Store,
};
use serde_json::Value;
use tokio::sync::{broadcast, RwLock};

/// Refresh posts two batches: a fresh proposal plus a duplicate of an existing
/// item, then the same fresh URL again. The duplicate rows must be recorded
/// without creating items.
const FIXTURE: &str = r#"
import json
import os
import sys
import time
import urllib.error
import urllib.request

mode = sys.argv[1]
base = os.environ["LESTUDS_API_URL"]
token = os.environ["LESTUDS_TOKEN"]
run = os.environ["LESTUDS_RUN_ID"]
section = os.environ["LESTUDS_SECTION"]

def post(path, payload):
    request = urllib.request.Request(
        base + path,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Authorization": "Bearer " + token,
            "Content-Type": "application/json",
        },
        method="POST",
    )
    try:
        with urllib.request.urlopen(request, timeout=5) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        return error.code, json.load(error)

if mode == "refresh":
    first = [
        {
            "url": "https://example.com/fresh-e2e",
            "title": "Fresh e2e proposal",
            "medium": "article",
            "rationale": "The refresh fixture proposed this.",
        },
        {
            "url": "https://example.com/existing-e2e",
            "title": "Existing e2e article",
            "medium": "article",
            "rationale": "This collides with an existing item.",
        },
    ]
    status, payload = post("/api/v1/suggestions", {"run_id": run, "items": first})
    print("refresh-first=%d recorded=%d" % (status, len(payload["items"])), flush=True)
    status, payload = post("/api/v1/suggestions", {
        "run_id": run,
        "items": [{
            "url": "https://example.com/fresh-e2e",
            "title": "Fresh e2e proposal",
            "medium": "article",
            "rationale": "Posted twice on purpose.",
        }],
    })
    print("refresh-second=%d recorded=%d" % (status, len(payload["items"])), flush=True)
elif mode == "audit":
    archive_id, replace_id, delete_id = sys.argv[2:5]
    status, payload = post("/api/v1/audits", {
        "run_id": run,
        "verdicts": [
            {
                "item_id": archive_id,
                "grade": "dated",
                "reason": "The fixture proposes archiving.",
                "proposed_action": "archive",
            },
            {
                "item_id": replace_id,
                "grade": "superseded",
                "reason": "The fixture found a replacement.",
                "replacement_url": "https://example.com/replacement-e2e",
                "proposed_action": "replace",
            },
            {
                "item_id": delete_id,
                "grade": "broken",
                "reason": "The fixture proposes deleting.",
                "proposed_action": "delete",
            },
        ],
    })
    print("audit=%d recorded=%d" % (status, len(payload["items"])), flush=True)
elif mode == "cap":
    items = [{
        "url": "https://example.com/cap-e2e-%d" % index,
        "title": "Cap e2e %d" % index,
        "medium": "article",
        "rationale": "Over the per-run cap.",
    } for index in range(11)]
    status, payload = post("/api/v1/suggestions", {"run_id": run, "items": items})
    code = payload.get("error", {}).get("code", "")
    print("cap-status=%d code=%s" % (status, code), flush=True)
elif mode == "timeout":
    print("token=" + token, flush=True)
    print("token=" + token, file=sys.stderr, flush=True)
    time.sleep(5)
elif mode == "ok":
    print("second-run-ok", flush=True)
else:
    print("unknown fixture mode " + mode, flush=True)
    sys.exit(2)
"#;

struct TestApi {
    /// Keeps the fixture and database alive for the test.
    home: tempfile::TempDir,
    handle: ApiHandle,
    token: String,
    section: SectionId,
    fixture: PathBuf,
}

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

fn python3() -> String {
    // Commands run with a cleared environment, so prefer the system interpreter
    // over a version-manager shim that needs PATH/asdf.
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
    panic!("python3 is required for the freshness acceptance fixture");
}

fn start_api(command_timeout: Duration) -> TestApi {
    let home = tempfile::tempdir().expect("tempdir");
    let fixture = home.path().join("freshness_e2e_fixture.py");
    fs::write(&fixture, FIXTURE).expect("write fixture");

    let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
    store.migrate().expect("migrate");
    let section = store
        .insert_section_with_kind("AI", SectionKind::Evergreen, &UuidGen)
        .expect("section")
        .id;
    drop(store);

    let config = Config::load(home.path()).expect("config");
    let token = Token::load_or_create(home.path()).expect("token");
    let exposed = token.expose().to_string();
    let (events, _receiver) = broadcast::channel(64);
    let handle = start(ApiConfig {
        home: home.path().to_path_buf(),
        store: Arc::new(Store::open(&home.path().join("lestuds.db")).expect("store")),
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
    })
    .expect("start api");
    TestApi {
        home,
        handle,
        token: exposed,
        section,
        fixture,
    }
}

fn base(api: &TestApi) -> String {
    format!("http://{}", api.handle.addr)
}

fn get(api: &TestApi, path: &str) -> (u16, Value) {
    let response = agent()
        .get(format!("{}{path}", base(api)))
        .header("Authorization", bearer(&api.token))
        .call()
        .expect("authorized get");
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn post_json(api: &TestApi, path: &str, body: &Value) -> (u16, Value) {
    let response = agent()
        .post(format!("{}{path}", base(api)))
        .header("Authorization", bearer(&api.token))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .expect("authorized post");
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn post_empty(api: &TestApi, path: &str) -> (u16, Value) {
    let response = agent()
        .post(format!("{}{path}", base(api)))
        .header("Authorization", bearer(&api.token))
        .send_empty()
        .expect("authorized empty post");
    let status = response.status().as_u16();
    (status, read_json(response))
}

fn capture(api: &TestApi, url: &str, title: &str) -> Value {
    let (status, item) = post_json(
        api,
        "/api/v1/items",
        &serde_json::json!({
            "url": url,
            "title": title,
            "section_id": api.section.to_string(),
        }),
    );
    assert_eq!(status, 201, "capture {url}");
    item
}

fn command(api: &TestApi, mode: &str) -> Vec<String> {
    vec![
        python3(),
        api.fixture.to_string_lossy().into_owned(),
        mode.to_string(),
    ]
}

fn configure(api: &TestApi, refresh: Vec<String>, audit: Vec<String>) {
    let mut config = api.handle.config.blocking_write();
    config
        .section_commands
        .insert(api.section.to_string(), CommandSpec { refresh, audit });
    // Persist the same shape a settings save writes, so the configured command
    // is not just a test-only in-memory shortcut.
    config.save(api.home.path()).expect("save section commands");
}

fn wait_terminal(api: &TestApi, run_id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (status, run) = get(api, &format!("/api/v1/runs/{run_id}"));
        assert_eq!(status, 200, "read run");
        if run["status"] != "running" {
            return run;
        }
        assert!(Instant::now() < deadline, "run did not finish: {run}");
        sleep(Duration::from_millis(25));
    }
}

fn trigger(api: &TestApi, kind: &str) -> Value {
    let (status, run) = post_json(
        api,
        &format!("/api/v1/sections/{}/{kind}", api.section),
        &serde_json::json!({}),
    );
    assert_eq!(status, 202, "trigger {kind}: {run}");
    run
}

#[test]
fn refresh_command_files_reviewable_suggestions_and_records_duplicates() {
    let api = start_api(COMMAND_TIMEOUT);
    let existing = capture(
        &api,
        "https://example.com/existing-e2e",
        "Existing e2e article",
    );
    let existing_priority = existing["priority"].as_f64().expect("priority");
    configure(&api, command(&api, "refresh"), Vec::new());

    let run = trigger(&api, "refresh");
    let run_id = run["id"].as_str().expect("run id").to_string();
    let finished = wait_terminal(&api, &run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    assert_eq!(finished["proposal_count"], 3, "{finished}");
    let log = finished["log_excerpt"].as_str().expect("log excerpt");
    assert!(log.contains("refresh-first=201 recorded=2"), "{log}");
    assert!(log.contains("refresh-second=201 recorded=1"), "{log}");

    let (status, reviews) = get(&api, "/api/v1/reviews");
    assert_eq!(status, 200);
    let suggestions = reviews["suggestions"].as_array().expect("suggestions");
    assert_eq!(suggestions.len(), 1, "{reviews}");
    assert_eq!(suggestions[0]["title"], "Fresh e2e proposal");
    assert_eq!(suggestions[0]["section_name"], "AI");
    assert!(
        reviews["verdicts"].as_array().expect("verdicts").is_empty(),
        "{reviews}"
    );

    let (_, recorded) = get(&api, &format!("/api/v1/suggestions?run={run_id}"));
    let recorded = recorded.as_array().expect("recorded suggestions");
    assert_eq!(recorded.len(), 3);
    let duplicates = recorded
        .iter()
        .filter(|suggestion| suggestion["status"] == "duplicate")
        .collect::<Vec<_>>();
    assert_eq!(duplicates.len(), 2, "{recorded:?}");
    assert!(duplicates
        .iter()
        .any(|suggestion| { suggestion["existing_item_id"].as_str() == existing["id"].as_str() }));
    assert!(duplicates
        .iter()
        .any(|suggestion| suggestion["existing_item_id"] == Value::Null));

    let pending = recorded
        .iter()
        .find(|suggestion| suggestion["status"] == "pending")
        .expect("pending suggestion");
    let (status, accepted) = post_empty(
        &api,
        &format!(
            "/api/v1/suggestions/{}/accept",
            pending["id"].as_str().expect("suggestion id")
        ),
    );
    assert_eq!(status, 200, "{accepted}");
    let item_id = accepted["item_id"].as_str().expect("accepted item id");
    let (status, item) = get(&api, &format!("/api/v1/items/{item_id}"));
    assert_eq!(status, 200);
    assert_eq!(item["state"], "queued", "{item}");
    assert_eq!(item["section_id"], api.section.to_string(), "{item}");
    let accepted_priority = item["priority"].as_f64().expect("priority");
    assert!(
        accepted_priority > existing_priority,
        "accepted suggestion must append at the lane tail: {accepted_priority} <= {existing_priority}"
    );

    // The two duplicate postings are history, not items: only the seeded item
    // and the one accepted proposal exist in the section.
    let (_, page) = get(
        &api,
        &format!("/api/v1/items?section={}&limit=100", api.section),
    );
    assert_eq!(page["items"].as_array().expect("items").len(), 2, "{page}");
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one acceptance scenario proves archive, replace and confirmed delete together"
)]
fn audit_verdicts_review_archive_replace_and_delete_confirmation() {
    let api = start_api(COMMAND_TIMEOUT);
    let archive = capture(
        &api,
        "https://example.com/archive-target-e2e",
        "Archive target",
    );
    let replace = capture(
        &api,
        "https://example.com/replace-target-e2e",
        "Replace target",
    );
    let delete = capture(
        &api,
        "https://example.com/delete-target-e2e",
        "Delete target",
    );
    configure(&api, Vec::new(), {
        let mut argv = command(&api, "audit");
        argv.push(archive["id"].as_str().expect("archive id").to_string());
        argv.push(replace["id"].as_str().expect("replace id").to_string());
        argv.push(delete["id"].as_str().expect("delete id").to_string());
        argv
    });

    let run = trigger(&api, "audit");
    let run_id = run["id"].as_str().expect("run id").to_string();
    let finished = wait_terminal(&api, &run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    assert_eq!(finished["proposal_count"], 3, "{finished}");
    assert!(
        finished["log_excerpt"]
            .as_str()
            .is_some_and(|log| log.contains("audit=201 recorded=3")),
        "{finished}"
    );

    let (status, reviews) = get(&api, "/api/v1/reviews");
    assert_eq!(status, 200);
    let verdicts = reviews["verdicts"].as_array().expect("verdicts");
    assert_eq!(verdicts.len(), 3, "{reviews}");
    let verdict_for = |item: &Value| {
        verdicts
            .iter()
            .find(|verdict| verdict["item_id"] == item["id"])
            .expect("verdict for item")
            .clone()
    };
    let archive_verdict = verdict_for(&archive);
    let replace_verdict = verdict_for(&replace);
    let delete_verdict = verdict_for(&delete);

    let (status, accepted) = post_json(
        &api,
        &format!(
            "/api/v1/verdicts/{}/accept",
            archive_verdict["id"].as_str().expect("archive verdict")
        ),
        &serde_json::json!({}),
    );
    assert_eq!(status, 200, "{accepted}");
    let (_, archived) = get(
        &api,
        &format!(
            "/api/v1/items/{}",
            archive["id"].as_str().expect("archive id")
        ),
    );
    assert_eq!(archived["state"], "archived", "{archived}");

    let old_priority = replace["priority"].as_f64().expect("replace priority");
    let (status, accepted) = post_json(
        &api,
        &format!(
            "/api/v1/verdicts/{}/accept",
            replace_verdict["id"].as_str().expect("replace verdict")
        ),
        &serde_json::json!({}),
    );
    assert_eq!(status, 200, "{accepted}");
    let replacement_id = accepted["item_id"].as_str().expect("replacement id");
    let (_, old) = get(
        &api,
        &format!(
            "/api/v1/items/{}",
            replace["id"].as_str().expect("replace id")
        ),
    );
    assert_eq!(old["state"], "archived", "{old}");
    let (status, replacement) = get(&api, &format!("/api/v1/items/{replacement_id}"));
    assert_eq!(status, 200);
    assert_eq!(replacement["state"], "queued", "{replacement}");
    assert_eq!(
        replacement["section_id"],
        api.section.to_string(),
        "{replacement}"
    );
    assert_eq!(replacement["url"], "https://example.com/replacement-e2e");
    let replacement_priority = replacement["priority"].as_f64().expect("priority");
    assert!(
        (replacement_priority - old_priority).abs() < f64::EPSILON,
        "replace must keep the lane priority: {replacement_priority} != {old_priority}"
    );

    let delete_path = format!(
        "/api/v1/verdicts/{}/accept",
        delete_verdict["id"].as_str().expect("delete verdict")
    );
    let (status, body) = post_json(&api, &delete_path, &serde_json::json!({}));
    assert_eq!(status, 409, "{body}");
    assert_eq!(error_code(&body), "confirmation_required");
    assert_eq!(
        get(
            &api,
            &format!(
                "/api/v1/items/{}",
                delete["id"].as_str().expect("delete id")
            ),
        )
        .0,
        200,
        "an unconfirmed delete must not remove the item"
    );

    let (status, accepted) = post_json(&api, &delete_path, &serde_json::json!({ "confirm": true }));
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["item_id"], Value::Null);
    assert_eq!(
        get(
            &api,
            &format!(
                "/api/v1/items/{}",
                delete["id"].as_str().expect("delete id")
            ),
        )
        .0,
        404
    );
}

#[test]
fn timed_out_command_fails_with_a_redacted_tail_and_allows_a_retry() {
    let api = start_api(Duration::from_millis(500));
    configure(&api, command(&api, "timeout"), Vec::new());

    let run = trigger(&api, "refresh");
    let run_id = run["id"].as_str().expect("run id").to_string();
    let finished = wait_terminal(&api, &run_id);
    assert_eq!(finished["status"], "failed", "{finished}");
    let log = finished["log_excerpt"].as_str().expect("log excerpt");
    assert!(log.contains("timed out"), "{log}");
    assert!(log.contains("token=[redacted]"), "{log}");
    assert!(
        !log.contains(&api.token),
        "the live token must not survive in the run log: {log}"
    );

    // Once the run is terminal its section/kind lock is gone, so a second
    // trigger is accepted rather than returning `already_running`.
    configure(&api, command(&api, "ok"), Vec::new());
    let retry = trigger(&api, "refresh");
    assert_ne!(retry["id"], run["id"]);
    let retry_id = retry["id"].as_str().expect("retry id");
    let retried = wait_terminal(&api, retry_id);
    assert_eq!(retried["status"], "finished", "{retried}");
    assert!(
        retried["log_excerpt"]
            .as_str()
            .is_some_and(|log| log.contains("second-run-ok")),
        "{retried}"
    );
}

#[test]
fn suggestion_cap_is_enforced_through_the_command_path() {
    let api = start_api(COMMAND_TIMEOUT);
    configure(&api, command(&api, "cap"), Vec::new());

    let run = trigger(&api, "refresh");
    let run_id = run["id"].as_str().expect("run id").to_string();
    let finished = wait_terminal(&api, &run_id);
    assert_eq!(finished["status"], "finished", "{finished}");
    assert_eq!(finished["proposal_count"], 0, "{finished}");
    let log = finished["log_excerpt"].as_str().expect("log excerpt");
    assert!(log.contains("cap-status=409 code=suggestion_cap"), "{log}");

    let (_, suggestions) = get(&api, &format!("/api/v1/suggestions?run={run_id}"));
    assert!(
        suggestions.as_array().expect("suggestions").is_empty(),
        "a rejected cap batch inserts nothing: {suggestions}"
    );
}
