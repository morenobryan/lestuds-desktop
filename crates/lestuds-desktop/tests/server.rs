//! App hosting fallback and change-inbox forwarding, without a UI.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use lestuds_api::{ChangeEvent, ChangeKind};
use lestuds_core::{Clock, ExtractionStatus, SectionKind, SystemClock, UuidGen};
use lestuds_desktop::server::{ChangeInbox, HostedApi, ServerState};
use lestuds_desktop::Session;
use lestuds_store::config::Config;
use lestuds_store::RunKind;
use time::OffsetDateTime;
use tiny_http::{Header, Response, Server};
use tokio::sync::broadcast;

const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>Fallback Article</title></head>
<body><article><h1>Fallback Article</h1>
<p>The worker still extracts while the API port is occupied by another process.</p>
</article></body></html>"#;

struct ArticleServer {
    url: String,
    hits: Arc<AtomicUsize>,
    server: Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ArticleServer {
    fn start() -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("article server"));
        let url = format!("http://{}", server.server_addr());
        let cloned = Arc::clone(&server);
        let hits = Arc::new(AtomicUsize::new(0));
        let thread_hits = Arc::clone(&hits);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                thread_hits.fetch_add(1, Ordering::SeqCst);
                let content_type =
                    Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                        .expect("content type");
                let _ = request.respond(Response::from_string(ARTICLE).with_header(content_type));
            }
        });
        Self {
            url,
            hits,
            server,
            thread: Some(thread),
        }
    }
}

impl Drop for ArticleServer {
    fn drop(&mut self) {
        self.server.unblock();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        thread::sleep(Duration::from_millis(10));
    }
    condition()
}

#[test]
fn change_inbox_forwards_events_and_stays_quiet_without_them() {
    let (events, receiver) = broadcast::channel(8);
    let inbox = ChangeInbox::spawn(receiver).expect("change inbox");

    thread::sleep(Duration::from_millis(120));
    assert!(
        !inbox.take_pending(),
        "no event must mean no scheduled refresh"
    );

    for kind in [
        ChangeKind::Captured,
        ChangeKind::Triaged,
        ChangeKind::Completed,
        ChangeKind::Extracted,
        ChangeKind::Progressed,
        ChangeKind::ReviewProposed,
        ChangeKind::ReviewDecided,
    ] {
        events
            .send(ChangeEvent::new(kind))
            .expect("send coalesced event");
    }
    assert!(
        wait_until(|| inbox.has_pending(), Duration::from_secs(2)),
        "the std thread must forward a broadcast into the queue"
    );
    assert!(
        inbox.take_pending(),
        "several events in one window produce one refresh"
    );
    assert!(!inbox.take_pending(), "a drain clears the debounced flag");

    events
        .send(ChangeEvent::new(ChangeKind::Extracted))
        .expect("send second event");
    assert!(wait_until(|| inbox.has_pending(), Duration::from_secs(2)));
    assert!(inbox.take_pending());
}

#[test]
fn change_events_schedule_controller_refresh_only_when_due() {
    let (events, receiver) = broadcast::channel(8);
    let inbox = ChangeInbox::spawn(receiver).expect("change inbox");
    let home = tempfile::tempdir().expect("tempdir");
    let mut controller = Session::open(home.path()).expect("controller opens");
    let initial = controller.refresh_generation();

    assert!(
        !controller.consume_change_refresh(&inbox),
        "silence must not schedule a refresh"
    );
    assert_eq!(controller.refresh_generation(), initial);

    events
        .send(ChangeEvent::new(ChangeKind::Captured))
        .expect("send event");
    assert!(wait_until(|| inbox.has_pending(), Duration::from_secs(2)));
    assert!(
        controller.consume_change_refresh(&inbox),
        "a forwarded event must schedule exactly one refresh"
    );
    assert!(controller.refresh_generation() > initial);
    assert!(!controller.consume_change_refresh(&inbox));
}

#[test]
fn pairing_inbox_forwards_prompts_and_clears_after_denial() {
    let home = tempfile::tempdir().expect("tempdir");
    let controller = Session::open(home.path()).expect("controller opens");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save config");
    let hosted = HostedApi::start(home.path(), controller.store());
    let manager = hosted.pairing().expect("desktop pairing manager").clone();
    let inbox = hosted
        .pairing_inbox()
        .expect("pairing inbox available")
        .expect("pairing inbox spawns");

    thread::sleep(Duration::from_millis(120));
    assert!(
        inbox.take_pending().is_none(),
        "no request must mean no prompt"
    );

    let origin = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let created = manager
        .request(origin, "lestuds for Chrome", OffsetDateTime::now_utc())
        .expect("pair request");
    let mut prompts = None;
    assert!(
        wait_until(
            || {
                inbox.take_pending().is_some_and(|snapshot| {
                    prompts = Some(snapshot);
                    true
                })
            },
            Duration::from_secs(2)
        ),
        "the pairing inbox must forward a new prompt"
    );
    let prompts = prompts.expect("prompt snapshot");
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].id, created.id);
    assert_eq!(prompts[0].origin, origin);
    assert_eq!(prompts[0].client_name, "lestuds for Chrome");

    manager
        .deny(&created.id, OffsetDateTime::now_utc())
        .expect("deny");
    let mut cleared = None;
    assert!(
        wait_until(
            || {
                inbox.take_pending().is_some_and(|snapshot| {
                    cleared = Some(snapshot);
                    true
                })
            },
            Duration::from_secs(2)
        ),
        "a denial must clear the visible prompt"
    );
    assert_eq!(
        cleared.expect("cleared snapshot"),
        Vec::<lestuds_api::PairPrompt>::new()
    );
}

#[test]
fn canonical_desktop_start_reconciles_a_fresh_running_run() {
    let home = tempfile::tempdir().expect("tempdir");
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    let mut config = Config::load(home.path()).expect("config");
    config.port = port;
    config.save(home.path()).expect("save config");

    let controller = Session::open(home.path()).expect("controller opens");
    let store = controller.store();
    let section = store
        .insert_section_with_kind("Reading", SectionKind::Evergreen, &UuidGen)
        .expect("section");
    let run = store
        .create_run(RunKind::Refresh, section.id, SystemClock.now())
        .expect("running run");

    let mut hosted = HostedApi::start(home.path(), Arc::clone(&store));
    assert!(
        matches!(hosted.state(), ServerState::Running(_)),
        "the free configured port must bind"
    );
    let run = store.get_run(run.id).expect("get run").expect("run");
    assert_eq!(run.status, lestuds_store::RunStatus::Failed);
    assert_eq!(run.log_excerpt.as_deref(), Some("interrupted"));
    hosted.shutdown();
}

#[test]
fn occupied_port_reports_unavailable_and_leaves_the_controller_usable() {
    let home = tempfile::tempdir().expect("tempdir");
    let controller = Session::open(home.path()).expect("controller opens");
    let blocker = TcpListener::bind(("127.0.0.1", 0)).expect("blocker");
    let port = blocker.local_addr().expect("addr").port();
    let mut config = Config::load(home.path()).expect("config");
    config.port = port;
    config.save(home.path()).expect("save config");

    let mut hosted = HostedApi::start(home.path(), controller.store());
    match hosted.state() {
        ServerState::Unavailable(message) => {
            assert!(
                message.contains("API unavailable (port in use)"),
                "message: {message}"
            );
        }
        ServerState::Running(_) => panic!("the occupied port must not bind"),
    }
    assert!(
        controller.inbox().is_empty(),
        "the study loop must keep working without the API"
    );
    hosted.shutdown();
    drop(blocker);
}

#[test]
fn unavailable_api_still_captures_refreshes_and_extracts() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut controller = Session::open(home.path()).expect("controller opens");
    let blocker = TcpListener::bind(("127.0.0.1", 0)).expect("blocker");
    let port = blocker.local_addr().expect("addr").port();
    let mut config = Config::load(home.path()).expect("config");
    config.port = port;
    config.save(home.path()).expect("save config");
    let article = ArticleServer::start();
    let mut hosted = HostedApi::start(home.path(), controller.store());
    assert!(matches!(hosted.state(), ServerState::Unavailable(_)));

    let now = OffsetDateTime::now_utc();
    controller
        .capture(&format!("{}/fallback", article.url), now)
        .expect("capture still works");
    controller.refresh(now).expect("refresh still works");
    assert_eq!(controller.inbox().len(), 1);

    hosted.trigger_extraction();
    assert!(
        wait_until(
            || {
                controller.refresh(now).expect("refresh while extracting");
                controller
                    .inbox()
                    .first()
                    .is_some_and(|item| item.extraction_status == ExtractionStatus::Ok)
            },
            Duration::from_secs(8),
        ),
        "the app worker must still extract while the API port is occupied"
    );
    hosted.shutdown();
}

#[test]
fn a_free_port_starts_a_running_server() {
    let home = tempfile::tempdir().expect("tempdir");
    let controller = Session::open(home.path()).expect("controller opens");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save config");

    let hosted = HostedApi::start(home.path(), controller.store());
    assert!(matches!(hosted.state(), ServerState::Running(_)));
    assert!(hosted.status_message().is_none());
    assert!(hosted.addr().is_some());
}

#[test]
fn change_inbox_wakes_the_core_without_a_poll_and_drops_promptly() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let (events, receiver) = broadcast::channel(8);
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&wakes);
    let inbox = ChangeInbox::spawn_with_wake(
        receiver,
        Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .expect("change inbox");

    thread::sleep(Duration::from_millis(100));
    assert_eq!(wakes.load(Ordering::SeqCst), 0, "idle means no wakeups");

    events
        .send(ChangeEvent::new(ChangeKind::Captured))
        .expect("send");
    assert!(wait_until(
        || wakes.load(Ordering::SeqCst) == 1,
        Duration::from_secs(2)
    ));
    assert!(inbox.take_pending());

    // The sender is still alive, yet dropping the inbox must not wait for an event.
    let started = std::time::Instant::now();
    drop(inbox);
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(events);
}

#[test]
fn manual_extract_with_the_api_running_goes_through_the_api_worker_once() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut session = Session::open(home.path()).expect("session opens");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save config");
    let article = ArticleServer::start();
    let hosted = HostedApi::start(home.path(), session.store());
    assert!(matches!(hosted.state(), ServerState::Running(_)));
    let trigger = hosted.extraction_trigger();
    assert!(trigger.is_running(), "the API worker loop is the extractor");
    session.set_extraction_trigger(trigger);
    let inbox = hosted.change_inbox().expect("change inbox");

    let now = OffsetDateTime::now_utc();
    session
        .capture(&format!("{}/manual", article.url), now)
        .expect("capture");
    let report = session.extract_pending(now).expect("extract");

    assert_eq!(report.succeeded, 1);
    assert_eq!(article.hits.load(Ordering::SeqCst), 1, "fetched once");
    assert_eq!(
        session.inbox().first().map(|item| item.extraction_status),
        Some(ExtractionStatus::Ok)
    );
    assert!(
        wait_until(|| inbox.has_pending(), Duration::from_secs(2)),
        "the worker's Extracted event reaches the app"
    );
}

#[test]
fn retry_with_the_api_running_goes_through_the_api_worker_once() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut session = Session::open(home.path()).expect("session opens");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save config");
    let article = ArticleServer::start();
    let hosted = HostedApi::start(home.path(), session.store());
    let trigger = hosted.extraction_trigger();
    assert!(trigger.is_running());

    let now = OffsetDateTime::now_utc();
    let service = session.service_handle();
    session
        .service()
        .capture(&format!("{}/retry", article.url), now)
        .expect("capture");
    session.refresh(now).expect("refresh");
    let id = session.inbox().first().expect("captured item").id;
    let moment = session.moment();
    let (report, refresh) = lestuds_desktop::background::retry_extraction_and_refresh(
        &service, &trigger, id, &moment, now,
    );

    assert_eq!(report.expect("report").succeeded, 1);
    assert!(refresh.is_ok());
    assert_eq!(article.hits.load(Ordering::SeqCst), 1, "fetched once");
}

#[test]
fn extraction_still_works_when_no_worker_loop_is_running() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut session = Session::open(home.path()).expect("session opens");
    let mut config = Config::load(home.path()).expect("config");
    config.port = 0;
    config.save(home.path()).expect("save config");
    let article = ArticleServer::start();
    let mut hosted = HostedApi::start(home.path(), session.store());
    let trigger = hosted.extraction_trigger();
    hosted.shutdown();
    assert!(!trigger.is_running());
    session.set_extraction_trigger(trigger);

    let now = OffsetDateTime::now_utc();
    session
        .capture(&format!("{}/inline", article.url), now)
        .expect("capture");
    let report = session.extract_pending(now).expect("inline extract");

    assert_eq!(report.succeeded, 1);
    assert_eq!(article.hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        session.inbox().first().map(|item| item.extraction_status),
        Some(ExtractionStatus::Ok)
    );
}
