//! Single-flight extraction worker lifecycle and change-event tests.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lestuds_api::{ExtractionGate, ExtractionWorker, WorkerTrigger, WORKER_INTERVAL};
use lestuds_core::{Clock, Item, ItemId, Medium, NewItem, SystemClock};
use lestuds_store::Store;
use tempfile::TempDir;
use tiny_http::{Header, Response, Server};
use tokio::sync::{broadcast, Notify};

const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Worker Article</title>
</head>
<body>
  <article>
    <h1>Worker Article</h1>
    <p>The extraction worker claims one job per pass and stores the readable body.</p>
  </article>
</body>
</html>"#;

struct Fixture {
    _home: TempDir,
    store: Arc<Store>,
    gate: ExtractionGate,
    events: broadcast::Sender<lestuds_api::ChangeEvent>,
    notify: Arc<Notify>,
}

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
        store.migrate().expect("migrate");
        let (events, _receiver) = broadcast::channel(64);
        Self {
            _home: home,
            store: Arc::new(store),
            gate: ExtractionGate::default(),
            events,
            notify: Arc::new(Notify::new()),
        }
    }

    fn trigger(&self) -> WorkerTrigger {
        WorkerTrigger::new(
            Arc::clone(&self.gate),
            self.events.clone(),
            Arc::clone(&self.notify),
        )
    }

    fn capture(&self, url: &str) -> ItemId {
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some(url.to_owned()),
                title: "Worker capture".to_owned(),
                medium: Medium::Article,
                section_id: None,
                est_minutes: None,
            },
            SystemClock.now(),
        )
        .expect("item");
        self.store.insert_capture(&item, true).expect("capture");
        item.id
    }
}

/// A loopback article server that records hit count and maximum concurrency.
struct ArticleServer {
    url: String,
    hits: Arc<AtomicUsize>,
    max_concurrent: Arc<AtomicUsize>,
    server: Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ArticleServer {
    fn start(delay: Duration) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
        let url = format!("http://{}", server.server_addr());
        let hits = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let cloned = Arc::clone(&server);
        let thread_hits = Arc::clone(&hits);
        let thread_max = Arc::clone(&max_concurrent);
        let thread = thread::spawn(move || {
            let in_flight = Arc::new(AtomicUsize::new(0));
            while let Ok(request) = cloned.recv() {
                let current = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                thread_max.fetch_max(current, Ordering::SeqCst);
                thread_hits.fetch_add(1, Ordering::SeqCst);
                thread::sleep(delay);
                in_flight.fetch_sub(1, Ordering::SeqCst);
                let content_type =
                    Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                        .expect("content type");
                let _ = request
                    .respond(Response::from_string(ARTICLE.to_string()).with_header(content_type));
            }
        });
        Self {
            url,
            hits,
            max_concurrent,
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
        thread::sleep(Duration::from_millis(20));
    }
    condition()
}

fn extraction_status(store: &Store, id: ItemId) -> lestuds_core::ExtractionStatus {
    store
        .get_item(id)
        .expect("get item")
        .expect("item exists")
        .extraction_status
}

#[test]
fn worker_extracts_a_queued_job_and_emits_one_event() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(0));
    let id = fixture.capture(&format!("{}/article", article.url));
    let mut events = fixture.events.subscribe();
    let worker = ExtractionWorker::start(
        Arc::clone(&fixture.store),
        WORKER_INTERVAL,
        fixture.trigger(),
    )
    .expect("start worker");

    assert!(
        wait_until(
            || extraction_status(&fixture.store, id) == lestuds_core::ExtractionStatus::Ok,
            Duration::from_secs(5),
        ),
        "the loop must extract the queued article"
    );
    assert!(
        wait_until(
            || matches!(
                events.try_recv(),
                Ok(event) if event.kind == lestuds_api::ChangeKind::Extracted
            ),
            Duration::from_secs(2),
        ),
        "a pass that did work must emit an Extracted event"
    );
    assert_eq!(article.hits.load(Ordering::SeqCst), 1);
    worker.shutdown();
}

#[test]
fn two_triggers_for_one_job_claim_it_once() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(0));
    let id = fixture.capture(&format!("{}/once", article.url));
    let worker = ExtractionWorker::start(
        Arc::clone(&fixture.store),
        Duration::from_millis(50),
        fixture.trigger(),
    )
    .expect("start worker");

    fixture.notify.notify_one();
    fixture.notify.notify_one();
    assert!(
        wait_until(
            || extraction_status(&fixture.store, id) == lestuds_core::ExtractionStatus::Ok,
            Duration::from_secs(5),
        ),
        "the single job must be extracted"
    );
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        article.hits.load(Ordering::SeqCst),
        1,
        "a second trigger must not re-fetch an already completed job"
    );
    worker.shutdown();
}

#[test]
fn worker_does_not_emit_events_when_there_is_no_work() {
    let fixture = Fixture::new();
    let mut events = fixture.events.subscribe();
    let worker = ExtractionWorker::start(
        Arc::clone(&fixture.store),
        WORKER_INTERVAL,
        fixture.trigger(),
    )
    .expect("start worker");

    thread::sleep(Duration::from_millis(250));
    assert!(
        matches!(
            events.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ),
        "an idle pass must not emit a change event"
    );
    worker.shutdown();
}

#[test]
fn two_triggers_share_one_gated_pass_and_serialize_extraction() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(100));
    let first = fixture.capture(&format!("{}/one", article.url));
    let second = fixture.capture(&format!("{}/two", article.url));

    // Hold the process-wide gate so the loop cannot enter a pass yet.
    let guard = fixture.gate.lock().unwrap_or_else(PoisonError::into_inner);
    let worker = ExtractionWorker::start(
        Arc::clone(&fixture.store),
        WORKER_INTERVAL,
        fixture.trigger(),
    )
    .expect("start worker");
    fixture.notify.notify_one();
    fixture.notify.notify_one();
    thread::sleep(Duration::from_millis(300));

    assert_eq!(
        article.hits.load(Ordering::SeqCst),
        0,
        "two triggers must not run a pass while the shared gate is held"
    );
    assert_eq!(
        extraction_status(&fixture.store, first),
        lestuds_core::ExtractionStatus::Pending
    );
    assert_eq!(
        extraction_status(&fixture.store, second),
        lestuds_core::ExtractionStatus::Pending
    );

    drop(guard);

    assert!(
        wait_until(
            || extraction_status(&fixture.store, first) == lestuds_core::ExtractionStatus::Ok,
            Duration::from_secs(5),
        ),
        "the loop must process the first job after the gate is released"
    );
    assert!(
        wait_until(
            || extraction_status(&fixture.store, second) == lestuds_core::ExtractionStatus::Ok,
            Duration::from_secs(5),
        ),
        "a later pass must process the second job"
    );
    assert_eq!(
        article.max_concurrent.load(Ordering::SeqCst),
        1,
        "extraction passes must never overlap"
    );
    worker.shutdown();
}

#[test]
fn manual_passes_share_the_same_gate_as_the_worker_loop() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(120));
    fixture.capture(&format!("{}/manual-one", article.url));
    fixture.capture(&format!("{}/manual-two", article.url));

    let gate_a = Arc::clone(&fixture.gate);
    let gate_b = Arc::clone(&fixture.gate);
    let store_a = Arc::clone(&fixture.store);
    let store_b = Arc::clone(&fixture.store);
    let first = thread::spawn(move || lestuds_api::run_worker_gated(&store_a, 1, &gate_a));
    let second = thread::spawn(move || lestuds_api::run_worker_gated(&store_b, 1, &gate_b));
    let first = first.join().expect("first pass").expect("first report");
    let second = second.join().expect("second pass").expect("second report");

    assert_eq!(first.processed + second.processed, 2);
    assert_eq!(
        article.max_concurrent.load(Ordering::SeqCst),
        1,
        "manual passes holding the same gate must not overlap"
    );
}
