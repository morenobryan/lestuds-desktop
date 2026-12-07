//! Key routing through the app core: every branch of the GPUI shell's `on_key_down`
//! and every `KeyAction` of `dispatch_key`, driven without a window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

mod support;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_desktop::app::{Command, JobLabel, Tick};
use lestuds_desktop::View;
use lestuds_store::config::Config;
use lestuds_store::Store;
use serde_json::{json, Value};
use support::{fixed_now, harness, harness_with, Harness};

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn key(key: &str) -> Command {
    cmd(&json!({"type": "key", "key": key}))
}

fn key_with(key: &str, modifiers: &Value, repeat: bool) -> Command {
    cmd(&json!({"type": "key", "key": key, "modifiers": modifiers, "repeat": repeat}))
}

fn lane(name: &str, position: i32) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
        colour: None,
    }
}

fn queued(title: &str, medium: Medium, lane: &Section, priority: f64) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: (medium == Medium::Article).then(|| format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium,
            section_id: Some(lane.id),
            est_minutes: Some(5),
        },
        fixed_now(),
    )
    .unwrap();
    item.priority = priority;
    item
}

struct Seed {
    article: Item,
    project: Item,
}

/// A bench with one article (ranked first) and one project in a single lane.
fn bench_harness() -> (Harness, Seed) {
    let lane = lane("Study", 0);
    let article = queued("article", Medium::Article, &lane, 2.0);
    let project = queued("project", Medium::Project, &lane, 1.0);
    let seed = Seed {
        article: article.clone(),
        project: project.clone(),
    };
    let mut harness = harness_with(move |home| {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        store.insert_section(&lane).unwrap();
        store.insert_item(&article).unwrap();
        store.insert_item(&project).unwrap();
    });
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "refresh"})));
    harness.send(cmd(
        &json!({"type": "selectBench", "id": seed.article.id.to_string()}),
    ));
    (harness, seed)
}

fn http(port: u16, method: &str, path: &str, origin: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect API");
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    let status = response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|status| status.parse().ok())
        .expect("HTTP status");
    let body = response
        .split_once("\r\n\r\n")
        .map_or_else(String::new, |(_, body)| body.to_owned());
    (status, body)
}

#[test]
fn pairing_prompt_swallows_every_key_but_escape_denies() {
    let free = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    let port = free.local_addr().expect("addr").port();
    drop(free);
    let mut harness = harness_with(|home| {
        let mut config = Config::load(home).expect("config");
        config.port = port;
        config.save(home).expect("save config");
    });
    harness.settle();

    let origin = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let (status, body) = http(
        port,
        "POST",
        "/api/v1/pair/requests",
        origin,
        r#"{"client_name":"test client"}"#,
    );
    assert_eq!(status, 200, "{body}");
    let created: Value = serde_json::from_str(&body).expect("created json");
    let id = created["id"].as_str().expect("request id").to_owned();

    let deadline = Instant::now() + Duration::from_secs(5);
    while harness.state.pairing_ui().visible().is_none() && Instant::now() < deadline {
        harness.fire(Tick::ChangePoll);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(harness.state.pairing_ui().visible().is_some());

    let labels = harness.send(key("u"));
    assert!(labels.is_empty());
    assert!(
        harness.state.view_state().add.is_none(),
        "the prompt swallows `u`"
    );
    harness.send(key_with(",", &json!({"command": true}), false));
    assert_eq!(harness.state.controller().view(), View::Bench);
    assert!(harness.state.pairing_ui().visible().is_some());

    harness.send(key("escape"));
    assert!(
        harness.state.pairing_ui().visible().is_none(),
        "escape denies the prompt"
    );
    let (_, body) = http(
        port,
        "GET",
        &format!("/api/v1/pair/requests/{id}"),
        origin,
        "",
    );
    assert!(body.contains("denied"), "{body}");
}

#[test]
fn command_comma_opens_settings_and_command_k_toggles_the_palette() {
    let mut harness = harness();
    harness.settle();

    let labels = harness.send(key_with(",", &json!({"command": true}), false));
    assert_eq!(harness.state.controller().view(), View::Settings);
    assert!(labels.contains(&JobLabel::Settings), "{labels:?}");

    harness.send(key_with("k", &json!({"command": true}), false));
    assert!(harness.state.controller().search_palette_open());
    harness.send(key_with("k", &json!({"command": true}), false));
    assert!(!harness.state.controller().search_palette_open());
}

#[test]
fn palette_owns_keys_until_escape() {
    let (mut harness, seed) = bench_harness();
    harness.send(key_with("k", &json!({"command": true}), false));
    assert!(harness.state.controller().search_palette_open());

    // `x` is a query character here, never "complete the selected row".
    let labels = harness.send(key("x"));
    assert!(!labels.contains(&JobLabel::Complete), "{labels:?}");
    assert_eq!(harness.state.controller().search_palette().query, "x");
    assert!(harness
        .state
        .controller()
        .bench()
        .bench
        .entries
        .iter()
        .any(|entry| entry.item_id == seed.article.id));

    harness.send(key("escape"));
    assert!(!harness.state.controller().search_palette_open());
}

#[test]
fn settings_escape_cancels_edits_then_returns_to_bench() {
    let mut harness = harness();
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    harness.send(cmd(
        &json!({"type": "beginEdit", "field": {"type": "port"}}),
    ));
    assert!(harness.state.settings_ui().port_editing);

    harness.send(key("escape"));
    assert!(!harness.state.settings_ui().port_editing);
    assert_eq!(
        harness.state.controller().view(),
        View::Settings,
        "the first escape only cancels the edit"
    );

    harness.send(key("escape"));
    assert_eq!(harness.state.controller().view(), View::Bench);
}

#[test]
fn command_v_pastes_into_detail_or_opens_the_add_sheet() {
    let (mut harness, seed) = bench_harness();

    harness.send(cmd(
        &json!({"type": "paste", "text": "https://example.test/p\n"}),
    ));
    let add = harness
        .state
        .view_state()
        .add
        .expect("paste opens the sheet");
    assert_eq!(add.link.text, "https://example.test/p");
    assert_eq!(
        harness.labels(),
        vec![JobLabel::AddPreview],
        "the page is read at once"
    );
    // Never let the test reach the network: the preview is retired by closing.
    harness.send(key("escape"));
    harness.pending.clear();
    assert!(harness.state.view_state().add.is_none());

    harness.send(cmd(
        &json!({"type": "selectBench", "id": seed.project.id.to_string()}),
    ));
    harness.send_and_settle(key("enter"));
    assert_eq!(harness.state.controller().view(), View::Detail);
    harness.send(cmd(
        &json!({"type": "beginEdit", "field": {"type": "detail", "field": "notes"}}),
    ));
    harness.send(cmd(&json!({"type": "paste", "text": "line one\nline two"})));
    let detail = harness.state.controller().detail().expect("detail");
    assert_eq!(detail.notes_input, "line oneline two");
    assert!(
        harness.state.view_state().add.is_none(),
        "an active detail field wins the paste"
    );
}

#[test]
fn dispatch_table_matches_the_gpui_shell() {
    let cases: [(&str, bool, Vec<JobLabel>); 9] = [
        ("1", false, vec![JobLabel::Refresh]),
        ("u", false, vec![]),
        ("enter", false, vec![JobLabel::Open]),
        ("x", false, vec![JobLabel::Complete]),
        ("s", false, vec![JobLabel::Snooze]),
        ("f", false, vec![JobLabel::SetFocus]),
        ("J", true, vec![JobLabel::Move]),
        ("/", false, vec![JobLabel::Refresh]),
        ("i", false, vec![]),
    ];
    for (name, shift, expected) in cases {
        let (mut harness, _) = bench_harness();
        let labels = harness.send(key_with(name, &json!({"shift": shift}), false));
        assert_eq!(labels, expected, "key {name:?}");
    }

    let (mut harness, _) = bench_harness();
    harness.send(key("u"));
    assert!(harness.state.view_state().add.is_some(), "u still adds");
    let (mut harness, _) = bench_harness();
    harness.send(key("i"));
    assert_eq!(harness.state.controller().view(), View::Inbox);
}

#[test]
fn add_sheet_owns_the_keyboard_while_open() {
    let (mut harness, _) = bench_harness();
    harness.send(key("a"));
    assert!(harness.state.view_state().add.is_some());
    let labels = harness.send(key("i"));
    assert!(labels.is_empty());
    assert_eq!(
        harness.state.controller().view(),
        View::Bench,
        "plain keys do nothing under the sheet"
    );
    harness.send(key("escape"));
    assert!(harness.state.view_state().add.is_none());

    // A blank Return saves nothing and says what is missing.
    harness.send(key("a"));
    let labels = harness.send(cmd(&json!({"type": "submitAdd"})));
    assert!(labels.is_empty(), "{labels:?}");
    assert_eq!(
        harness
            .state
            .view_state()
            .add
            .expect("sheet")
            .error
            .as_deref(),
        Some("Add a title, or paste a link.")
    );

    // ⌘N opens it from anywhere but a text field.
    harness.send(key("escape"));
    harness.send(key_with("n", &json!({"command": true}), false));
    assert!(harness.state.view_state().add.is_some());
}

#[test]
fn repeat_and_modified_destructive_keys_are_inert() {
    let (mut harness, _) = bench_harness();
    let labels = harness.send(key_with("x", &json!({}), true));
    assert!(labels.is_empty(), "a held x must not complete: {labels:?}");

    let labels = harness.send(key_with("s", &json!({"command": true}), false));
    assert!(labels.is_empty(), "command-S must not snooze: {labels:?}");
    let labels = harness.send(key_with("x", &json!({"control": true}), false));
    assert!(labels.is_empty());
    assert!(harness.pending.is_empty());
}

// ---- ⌘← back to the list --------------------------------------------------------

fn command_left() -> Command {
    key_with("left", &json!({"command": true}), false)
}

#[test]
fn command_left_returns_from_an_item_screen_to_the_bench() {
    let (mut harness, seed) = bench_harness();
    harness.send(cmd(
        &json!({"type": "selectBench", "id": seed.project.id.to_string()}),
    ));
    harness.send_and_settle(key("enter"));
    assert_eq!(harness.state.controller().view(), View::Detail);
    harness.send_and_settle(command_left());
    assert_eq!(harness.state.controller().view(), View::Bench);
}

#[test]
fn command_left_closes_the_reader_back_to_the_bench() {
    let (mut harness, _) = bench_harness();
    harness.send_and_settle(key("enter"));
    assert_eq!(harness.state.controller().view(), View::Reader);
    harness.send_and_settle(command_left());
    assert_eq!(harness.state.controller().view(), View::Bench);
}

#[test]
fn command_left_leaves_an_active_item_field_alone() {
    let (mut harness, seed) = bench_harness();
    harness.send(cmd(
        &json!({"type": "selectBench", "id": seed.project.id.to_string()}),
    ));
    harness.send_and_settle(key("enter"));
    harness.send(cmd(
        &json!({"type": "beginEdit", "field": {"type": "detail", "field": "notes"}}),
    ));
    harness.send_and_settle(command_left());
    assert_eq!(harness.state.controller().view(), View::Detail);
    assert!(harness.state.controller().detail_active().is_some());
}
