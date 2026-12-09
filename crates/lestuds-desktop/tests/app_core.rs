//! The GPUI-free application core: startup wiring, polling, refresh ordering,
//! text echo revisions and the threaded runtime, driven without a window.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_desktop::app::view_state::Tone;
use lestuds_desktop::app::{AppCore, Command, Event, JobLabel, Tick};
use lestuds_desktop::calendar::CalendarAccess;
use lestuds_desktop::{Controller, View};
use lestuds_store::config::{Config, Token};
use lestuds_store::Store;
use serde_json::{json, Value};
use support::{deps, fixed_now, harness, harness_with, FakeCalendar};

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn section(name: &str, position: i32) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
        colour: None,
    }
}

fn queued_item(title: &str, section: &Section, est_minutes: u32, priority: f64) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: title.to_owned(),
            medium: Medium::Project,
            section_id: Some(section.id),
            est_minutes: Some(est_minutes),
        },
        fixed_now(),
    )
    .unwrap();
    item.priority = priority;
    item
}

fn entry_ids(controller: &Controller) -> Vec<ItemId> {
    controller
        .bench()
        .bench
        .entries
        .iter()
        .map(|entry| entry.item_id)
        .collect()
}

fn wait_until(mut condition: impl FnMut() -> bool, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    condition()
}

#[test]
fn open_wires_the_controller_like_the_gpui_shell() {
    let harness = harness();
    let labels = harness.labels();
    assert!(labels.contains(&JobLabel::Settings), "{labels:?}");
    assert!(labels.contains(&JobLabel::BackupDaily), "{labels:?}");
    assert!(
        !labels.contains(&JobLabel::CalendarPrefill),
        "calendar awareness is off by default: {labels:?}"
    );
    assert!(
        harness
            .timers
            .iter()
            .all(|timer| timer.tick != Tick::ChangePoll),
        "nothing polls the change inboxes any more"
    );
    assert!(harness
        .timers
        .iter()
        .any(|timer| timer.tick == Tick::BackupProbe && timer.after == Duration::from_secs(60)));
    assert!(harness.state.controller().run_trigger().is_some());
    assert!(
        harness.state.backup_ui().running,
        "the daily backup claims the card before its job runs"
    );
}

#[test]
fn occupied_port_is_a_banner_not_a_failure() {
    let blocker = TcpListener::bind(("127.0.0.1", 0)).expect("blocker");
    let port = blocker.local_addr().expect("addr").port();
    let mut harness = harness_with(|home| {
        let mut config = Config::load(home).expect("config");
        config.port = port;
        config.save(home).expect("save config");
    });
    let banners = harness.state.view_state().banners;
    assert!(
        banners.iter().any(|banner| banner.tone == Tone::Info
            && banner.text.contains("API unavailable (port in use)")),
        "{banners:?}"
    );
    drop(blocker);
}

fn post_capture(port: u16, token: &str, body: &str) -> u16 {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect API");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .expect("write timeout");
    let request = format!(
        "POST /api/v1/items HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    response
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|status| status.parse().ok())
        .expect("HTTP status")
}

#[test]
fn change_poll_refreshes_only_when_due_and_never_rearms() {
    let free = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    let port = free.local_addr().expect("addr").port();
    drop(free);
    let mut harness = harness_with(|home| {
        let mut config = Config::load(home).expect("config");
        config.port = port;
        config.save(home).expect("save config");
    });
    harness.settle();
    harness.timers.clear();

    let quiet = harness
        .state
        .handle(Event::Tick(Tick::ChangePoll), harness.now);
    assert!(!quiet.changed, "nothing pending means nothing changed");
    assert!(quiet.jobs.is_empty());
    assert!(quiet.timers.is_empty(), "the poll never re-arms itself");

    let (url, server, handle) = support::start_article_server();
    let token = Token::load_or_create(&harness.home).expect("token");
    let status = post_capture(
        port,
        token.expose(),
        &format!(r#"{{"url":"{url}/change-poll","title":"Change poll"}}"#),
    );
    assert_eq!(status, 201);

    let mut refreshed = false;
    assert!(
        wait_until(
            || {
                let output = harness
                    .state
                    .handle(Event::Tick(Tick::ChangePoll), harness.now);
                assert!(output.timers.is_empty(), "the poll never re-arms itself");
                if output.jobs.iter().any(|job| job.label == JobLabel::Refresh) {
                    assert!(output.changed);
                    refreshed = true;
                }
                refreshed
            },
            Duration::from_secs(5)
        ),
        "an API capture must make the next poll refresh"
    );
    support::stop_server(&server, handle);
}

#[test]
fn refresh_applies_only_the_newest_generation() {
    let mut harness = harness();
    harness.settle();
    let lane = section("Study", 0);
    let first = queued_item("first", &lane, 5, 1.0);
    let store = Store::open(&harness.home.join("lestuds.db")).unwrap();
    store.insert_section(&lane).unwrap();
    store.insert_item(&first).unwrap();

    harness.send(cmd(&json!({"type": "refresh"})));
    harness.send(cmd(&json!({"type": "refresh"})));
    let older = harness.pending.pop_front().expect("first refresh job");
    let newer = harness.pending.pop_front().expect("second refresh job");

    let done = newer.run();
    harness.state.handle(Event::Done(done), harness.now);
    assert_eq!(entry_ids(harness.state.controller()), vec![first.id]);

    // A write lands before the stale read, so applying it would be visible.
    let second = queued_item("second", &lane, 5, 2.0);
    store.insert_item(&second).unwrap();
    let done = older.run();
    harness.state.handle(Event::Done(done), harness.now);
    assert_eq!(
        entry_ids(harness.state.controller()),
        vec![first.id],
        "the older generation must be discarded"
    );
}

#[test]
fn text_revision_only_moves_on_rust_changes() {
    let title = json!({"type": "add", "field": "title"});
    let mut harness = harness();
    harness.send(cmd(&json!({"type": "openAdd"})));
    harness.send(cmd(&json!({"type": "beginEdit", "field": title})));
    harness.send(cmd(
        &json!({"type": "setText", "field": title, "text": "htt"}),
    ));
    let field = harness.state.view_state().add.expect("add sheet").title;
    assert_eq!(field.text, "htt");
    let revision = field.revision;

    harness.send(cmd(
        &json!({"type": "setText", "field": title, "text": "http"}),
    ));
    let field = harness.state.view_state().add.expect("add sheet").title;
    assert_eq!((field.text.as_str(), field.revision), ("http", revision));

    // Closing forgets the text; reopening hands the front end a new revision to adopt.
    harness.key("escape");
    assert!(harness.state.view_state().add.is_none());
    harness.send(cmd(&json!({"type": "openAdd"})));
    let field = harness.state.view_state().add.expect("add sheet").title;
    assert_eq!((field.text.as_str(), field.revision), ("", revision + 1));
}

#[test]
fn unknown_command_json_is_dropped() {
    for bad in [
        r#"{"type":"nope"}"#,
        r#"{"type":"selectBench","id":"not-a-uuid"}"#,
        "[]",
    ] {
        assert!(serde_json::from_str::<Command>(bad).is_err(), "{bad}");
    }

    let (sender, pushes) = mpsc::channel();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    write_port_zero(&home);
    let core = AppCore::start_with(
        move || {
            Ok(deps(
                &home,
                std::sync::Arc::new(FakeCalendar::new(CalendarAccess::Unavailable)),
            ))
        },
        Box::new(move |json| {
            let _ = sender.send(json);
        }),
    );
    wait_for_push(&pushes, |_| true);
    for bad in [
        r#"{"type":"nope"}"#,
        r#"{"type":"selectBench","id":"not-a-uuid"}"#,
        "[]",
        "not json",
    ] {
        core.send_json(bad.to_owned());
    }
    core.send_json(json!({"type": "navigate", "view": "inbox"}).to_string());
    let push = wait_for_push(&pushes, |push| push["state"]["view"] == "inbox");
    assert_eq!(push["kind"], "state");
    core.stop();
}

fn write_port_zero(home: &std::path::Path) {
    let mut config = Config::load(home).expect("config");
    config.port = 0;
    config.save(home).expect("save config");
}

fn wait_for_push(pushes: &mpsc::Receiver<String>, mut accept: impl FnMut(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        if let Ok(json) = pushes.recv_timeout(left) {
            let value: Value = serde_json::from_str(&json).expect("push is JSON");
            if accept(&value) {
                return value;
            }
        }
    }
    panic!("no matching push in time");
}

/// A sink that can park the core thread inside a push, so a test controls
/// exactly which commands are queued when the core next reads its inbox.
struct Gate {
    held: std::sync::Mutex<bool>,
    changed: std::sync::Condvar,
}

impl Gate {
    fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            held: std::sync::Mutex::new(false),
            changed: std::sync::Condvar::new(),
        })
    }

    fn hold(&self) {
        *self.held.lock().unwrap() = true;
    }

    fn release(&self) {
        *self.held.lock().unwrap() = false;
        self.changed.notify_all();
    }

    /// Called from the sink: park while held (bounded, so a failing test ends).
    #[allow(clippy::significant_drop_tightening)]
    fn park(&self, entered: &mpsc::Sender<()>) {
        let mut held = self.held.lock().unwrap();
        if !*held {
            return;
        }
        let _ = entered.send(());
        let deadline = Instant::now() + Duration::from_secs(20);
        while *held {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return;
            };
            held = self.changed.wait_timeout(held, left).unwrap().0;
        }
    }
}

#[test]
fn runtime_coalesces_and_dedupes_pushes() {
    let (sender, pushes) = mpsc::channel();
    let (entered_sender, entered) = mpsc::channel();
    let gate = Gate::new();
    let sink_gate = std::sync::Arc::clone(&gate);
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    write_port_zero(&home);
    let core = AppCore::start_with(
        move || {
            Ok(deps(
                &home,
                std::sync::Arc::new(FakeCalendar::new(CalendarAccess::Unavailable)),
            ))
        },
        Box::new(move |json| {
            let _ = sender.send(json);
            sink_gate.park(&entered_sender);
        }),
    );
    wait_for_push(&pushes, |_| true);
    core.send_json(json!({"type": "openAdd"}).to_string());
    wait_for_push(&pushes, |push| !push["state"]["add"].is_null());

    // Park the core inside a push, queue a burst behind it, then let it go: the
    // whole burst is one batch, so it must cost one push.
    gate.hold();
    core.send_json(json!({"type": "navigate", "view": "inbox"}).to_string());
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("the core parks in the sink");
    for index in 0..100 {
        core.send_json(
            json!({"type": "setText", "field": {"type": "add", "field": "title"}, "text": format!("http://example.test/{index}")})
                .to_string(),
        );
    }
    gate.release();
    let last = "http://example.test/99";
    let mut seen = Vec::new();
    wait_for_push(&pushes, |push| {
        let text = push["state"]["add"]["title"]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let burst = text.starts_with("http://example.test/");
        seen.push(text);
        burst
    });
    assert_eq!(
        seen.last().map(String::as_str),
        Some(last),
        "the first push that shows the burst shows all of it: {seen:?}"
    );

    // Re-navigating to the screen already showing changes nothing, so no push
    // repeats the previous one. Pushes are compared in arrival order.
    let mut stream = Vec::new();
    core.send_json(json!({"type": "navigate", "view": "inbox"}).to_string());
    core.send_json(
        json!({"type": "setText", "field": {"type": "add", "field": "title"}, "text": "sentinel"})
            .to_string(),
    );
    wait_for_push(&pushes, |push| {
        stream.push(push.clone());
        push["state"]["add"]["title"]["text"] == "sentinel"
    });
    for pair in stream.windows(2) {
        assert!(
            pair[0] != pair[1] || !pair[0]["effects"].as_array().unwrap().is_empty(),
            "an identical push was delivered twice: {}",
            pair[0]
        );
    }
    core.stop();
}

struct StuckCalendar {
    entered: std::sync::Mutex<mpsc::Sender<()>>,
    release: std::sync::Mutex<mpsc::Receiver<()>>,
}

impl lestuds_desktop::calendar::CalendarProvider for StuckCalendar {
    fn access(&self) -> CalendarAccess {
        let _ = self.entered.lock().unwrap().send(());
        let _ = self
            .release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(20));
        CalendarAccess::Unavailable
    }

    fn request_access(&self) -> CalendarAccess {
        CalendarAccess::Unavailable
    }

    fn busy(
        &self,
        _from: time::OffsetDateTime,
        _to: time::OffsetDateTime,
    ) -> Result<
        Vec<lestuds_desktop::calendar::BusyInterval>,
        lestuds_desktop::calendar::CalendarError,
    > {
        Ok(Vec::new())
    }
}

#[test]
fn stop_does_not_wait_for_a_running_job() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    let mut config = Config::load(&home).expect("config");
    config.port = 0;
    config.calendar_awareness = true;
    config.save(&home).expect("save config");
    let (entered_sender, entered) = mpsc::channel();
    let (release_sender, release) = mpsc::channel();
    let calendar = std::sync::Arc::new(StuckCalendar {
        entered: std::sync::Mutex::new(entered_sender),
        release: std::sync::Mutex::new(release),
    });
    let (sender, pushes) = mpsc::channel();
    let core = AppCore::start_with(
        move || {
            Ok(lestuds_desktop::app::AppDeps {
                home: home.clone(),
                calendar,
                backup_clock: std::sync::Arc::new(support::FixedClock(fixed_now())),
                opener: lestuds_desktop::app::flow_services::system_opener(),
            })
        },
        Box::new(move |json| {
            let _ = sender.send(json);
        }),
    );
    wait_for_push(&pushes, |_| true);
    entered
        .recv_timeout(Duration::from_secs(10))
        .expect("the calendar prefill job is running on a worker");

    let started = Instant::now();
    core.stop();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "stop waited for a running job: {:?}",
        started.elapsed()
    );
    let _ = release_sender.send(());
}

#[test]
fn a_panicked_backup_job_unsticks_the_backup_card() {
    let mut harness = harness();
    assert!(harness.state.backup_ui().running, "claimed at startup");
    let output = harness.state.handle(
        Event::Done(lestuds_desktop::app::Done::panicked(JobLabel::BackupDaily)),
        harness.now,
    );
    assert!(output.changed);
    assert!(!harness.state.backup_ui().running);
    assert!(harness.state.backup_ui().error.is_some());
}

#[test]
fn navigate_routes_like_the_nav_tabs() {
    let mut harness = harness();
    harness.settle();

    harness.send(cmd(&json!({"type": "navigate", "view": "inbox"})));
    assert_eq!(harness.state.controller().view(), View::Inbox);

    let labels = harness.send(cmd(&json!({"type": "navigate", "view": "review"})));
    assert_eq!(harness.state.controller().view(), View::Review);
    assert!(labels.contains(&JobLabel::Refresh), "{labels:?}");

    let labels = harness.send(cmd(&json!({"type": "navigate", "view": "settings"})));
    assert_eq!(harness.state.controller().view(), View::Settings);
    assert!(labels.contains(&JobLabel::Settings), "{labels:?}");

    harness.send(cmd(&json!({"type": "navigate", "view": "bench"})));
    assert_eq!(harness.state.controller().view(), View::Bench);
}

#[test]
fn startup_settles_into_a_loaded_settings_card_and_a_finished_backup() {
    let mut harness = harness();
    harness.settle();
    assert!(harness.state.settings_ui().state.is_some());
    assert!(!harness.state.backup_ui().running);
}

#[test]
fn startup_rearms_failed_extractions_in_a_job_not_on_the_core_thread() {
    use lestuds_store::JobKind;
    let mut id = None;
    let mut harness = harness_with(|home| {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some("https://example.test/dead".to_owned()),
                title: "dead".to_owned(),
                medium: Medium::Article,
                section_id: None,
                est_minutes: None,
            },
            fixed_now(),
        )
        .unwrap();
        store.insert_item(&item).unwrap();
        let job = store
            .enqueue_job(JobKind::Extract, item.id, fixed_now())
            .unwrap();
        store.fail_job(job, "boom", fixed_now(), 1).unwrap();
        id = Some(item.id);
    });
    let id = id.unwrap();
    assert_eq!(
        harness
            .state
            .controller()
            .inbox_extraction(id)
            .unwrap()
            .status,
        lestuds_core::ExtractionStatus::Failed,
        "opening must not re-arm on the core thread"
    );
    assert!(harness.labels().contains(&JobLabel::Refresh));
    harness.settle();
    assert_eq!(
        harness
            .state
            .controller()
            .inbox_extraction(id)
            .unwrap()
            .status,
        lestuds_core::ExtractionStatus::Pending
    );
}
