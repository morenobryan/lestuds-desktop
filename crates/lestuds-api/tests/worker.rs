//! Single-flight extraction worker lifecycle and change-event tests.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lestuds_api::{
    run_worker_loop, ChangeEvent, ChangeKind, ExtractionGate, ExtractionWorker, WorkerTrigger,
    WORKER_INTERVAL,
};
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

/// A loopback article server that serves each request on its own thread.
///
/// Unlike a single-threaded accept loop, this can genuinely overlap two fetches,
/// so a missing gate is observable in `max_concurrent`.
struct ArticleServer {
    url: String,
    hits: Arc<AtomicUsize>,
    max_concurrent: Arc<AtomicUsize>,
    server: Arc<Server>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Holds the first request open until the test releases it.
struct RequestLatch {
    arrived: AtomicBool,
    released: Mutex<bool>,
    condvar: Condvar,
}

impl RequestLatch {
    const fn new() -> Self {
        Self {
            arrived: AtomicBool::new(false),
            released: Mutex::new(false),
            condvar: Condvar::new(),
        }
    }

    fn arrive_and_wait(&self) {
        self.arrived.store(true, Ordering::SeqCst);
        let mut released = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        while !*released {
            released = self
                .condvar
                .wait(released)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(released);
    }

    fn has_arrived(&self) -> bool {
        self.arrived.load(Ordering::SeqCst)
    }

    fn release(&self) {
        let mut released = self.released.lock().unwrap_or_else(PoisonError::into_inner);
        *released = true;
        drop(released);
        self.condvar.notify_all();
    }
}

impl ArticleServer {
    fn start(delay: Duration) -> Self {
        Self::start_with_latch(delay, None)
    }

    fn start_with_latch(delay: Duration, latch: Option<Arc<RequestLatch>>) -> Self {
        let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
        let url = format!("http://{}", server.server_addr());
        let hits = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let cloned = Arc::clone(&server);
        let thread_hits = Arc::clone(&hits);
        let thread_max = Arc::clone(&max_concurrent);
        let thread_in_flight = Arc::clone(&in_flight);
        let thread = thread::spawn(move || {
            while let Ok(request) = cloned.recv() {
                let request_hits = Arc::clone(&thread_hits);
                let request_max = Arc::clone(&thread_max);
                let request_in_flight = Arc::clone(&thread_in_flight);
                let request_latch = latch.clone();
                // One thread per request so concurrent passes can actually overlap.
                thread::spawn(move || {
                    let current = request_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    request_max.fetch_max(current, Ordering::SeqCst);
                    request_hits.fetch_add(1, Ordering::SeqCst);
                    if let Some(latch) = &request_latch {
                        latch.arrive_and_wait();
                    }
                    thread::sleep(delay);
                    request_in_flight.fetch_sub(1, Ordering::SeqCst);
                    let content_type =
                        Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                            .expect("content type");
                    let _ = request.respond(
                        Response::from_string(ARTICLE.to_string()).with_header(content_type),
                    );
                });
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

fn ok_count(store: &Store, ids: &[ItemId]) -> usize {
    ids.iter()
        .filter(|id| extraction_status(store, **id) == lestuds_core::ExtractionStatus::Ok)
        .count()
}

fn wait_event(
    receiver: &mut broadcast::Receiver<ChangeEvent>,
    timeout: Duration,
) -> Option<ChangeEvent> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match receiver.try_recv() {
            Ok(event) => return Some(event),
            Err(broadcast::error::TryRecvError::Empty) => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(broadcast::error::TryRecvError::Closed) => return None,
        }
    }
    None
}

#[tokio::test]
async fn a_failing_pass_surfaces_once_without_spamming() {
    let home = tempfile::tempdir().expect("tempdir");
    // Deliberately never migrated: every claim fails with a store error.
    let store = Arc::new(Store::open(&home.path().join("lestuds.db")).expect("store"));
    let (events, _receiver) = broadcast::channel(4);
    let trigger = WorkerTrigger::new(ExtractionGate::default(), events, Arc::new(Notify::new()));
    let mut status = trigger.subscribe_status();
    let (shutdown_sender, shutdown_receiver) = tokio::sync::watch::channel(false);
    let task = run_worker_loop(store, Duration::from_millis(20), shutdown_receiver, trigger);

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && status.borrow().is_none() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let message = status
        .borrow()
        .clone()
        .expect("a failing pass must publish an error");
    assert!(
        message.contains("extraction pass failed"),
        "message: {message}"
    );

    // Mark the first notification seen; identical failures must not republish.
    status.borrow_and_update();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        !status.has_changed().expect("status channel stays open"),
        "repeated identical failures must not spam the banner"
    );

    shutdown_sender.send(true).expect("request shutdown");
    let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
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
fn loop_drains_a_backlog_without_waiting_and_a_trigger_wakes_an_idle_loop() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(30));
    let ids: Vec<ItemId> = (0..3)
        .map(|n| fixture.capture(&format!("{}/backlog-{n}", article.url)))
        .collect();
    let mut events = fixture.events.subscribe();
    // A long interval makes both a backlog drain and a Notify wake distinguishable
    // from polling.
    let worker = ExtractionWorker::start(
        Arc::clone(&fixture.store),
        Duration::from_secs(30),
        fixture.trigger(),
    )
    .expect("start worker");

    // Read the event first: it must already describe completed work.
    let event = wait_event(&mut events, Duration::from_secs(5)).expect("first Extracted event");
    assert_eq!(event.kind, ChangeKind::Extracted);
    assert!(
        ok_count(&fixture.store, &ids) >= 1,
        "the item must already be Ok when the event is observed"
    );

    // The whole backlog drains with no notify and a 30 s interval.
    assert!(
        wait_until(
            || ok_count(&fixture.store, &ids) == ids.len(),
            Duration::from_secs(5)
        ),
        "a pass that processed a job must loop again immediately"
    );
    assert_eq!(article.hits.load(Ordering::SeqCst), 3);

    // Now idle: a later capture is only picked up through the trigger.
    thread::sleep(Duration::from_millis(300));
    let late = fixture.capture(&format!("{}/late", article.url));
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        extraction_status(&fixture.store, late),
        lestuds_core::ExtractionStatus::Pending,
        "an empty queue waits for the trigger or the interval"
    );
    let triggered = Instant::now();
    fixture.notify.notify_one();
    assert!(
        wait_until(
            || extraction_status(&fixture.store, late) == lestuds_core::ExtractionStatus::Ok,
            Duration::from_secs(2)
        ),
        "the trigger wake must beat the polling interval"
    );
    assert!(triggered.elapsed() < Duration::from_secs(2));
    assert_eq!(article.hits.load(Ordering::SeqCst), 4);
    worker.shutdown();
}

#[test]
fn a_manual_pass_cannot_overlap_the_real_worker_loop() {
    let fixture = Fixture::new();
    let latch = Arc::new(RequestLatch::new());
    // The 300 ms post-release delay is the overlap window: an ungated manual
    // pass would start its second request while this first pass is still running.
    let article =
        ArticleServer::start_with_latch(Duration::from_millis(300), Some(Arc::clone(&latch)));
    let first = fixture.capture(&format!("{}/gated-one", article.url));
    let second = fixture.capture(&format!("{}/gated-two", article.url));
    let ids = [first, second];
    let worker = ExtractionWorker::start(
        Arc::clone(&fixture.store),
        Duration::from_secs(10),
        fixture.trigger(),
    )
    .expect("start worker");

    assert!(
        wait_until(|| latch.has_arrived(), Duration::from_secs(5)),
        "the loop must be inside its first fetch before the manual pass starts"
    );

    // The flag is set immediately before the gated call; release only after the
    // manual thread signals. The latch delay above, not a test sleep, is the
    // overlap window.
    let manual_started = Arc::new(AtomicBool::new(false));
    let gate = Arc::clone(&fixture.gate);
    let store = Arc::clone(&fixture.store);
    let signalled = Arc::clone(&manual_started);
    let manual = thread::spawn(move || {
        signalled.store(true, Ordering::SeqCst);
        lestuds_api::run_worker_gated(&store, 1, &gate)
    });
    if !wait_until(
        || manual_started.load(Ordering::SeqCst),
        Duration::from_secs(5),
    ) {
        latch.release();
        panic!("the manual pass did not reach its gated call");
    }
    latch.release();

    let report = manual.join().expect("manual pass").expect("manual report");
    assert_eq!(report.processed, 1, "the manual pass handles the other job");

    assert!(
        wait_until(
            || ok_count(&fixture.store, &ids) == 2,
            Duration::from_secs(10),
        ),
        "both jobs must finish"
    );
    assert_eq!(
        article.max_concurrent.load(Ordering::SeqCst),
        1,
        "the loop and manual pass must not fetch concurrently"
    );
    assert_eq!(article.hits.load(Ordering::SeqCst), 2);
    worker.shutdown();
}

#[test]
fn run_until_idle_with_a_loop_drains_the_queue_through_it_without_a_second_pass() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(0));
    let first = fixture.capture(&format!("{}/one", article.url));
    let second = fixture.capture(&format!("{}/two", article.url));
    let trigger = fixture.trigger();
    let worker =
        ExtractionWorker::start(Arc::clone(&fixture.store), WORKER_INTERVAL, trigger.clone())
            .expect("start worker");

    let report = trigger.run_until_idle(&fixture.store).expect("run");

    assert_eq!(report.succeeded, 2, "both queued jobs are reported");
    assert_eq!(
        extraction_status(&fixture.store, first),
        lestuds_core::ExtractionStatus::Ok
    );
    assert_eq!(
        extraction_status(&fixture.store, second),
        lestuds_core::ExtractionStatus::Ok
    );
    assert_eq!(article.hits.load(Ordering::SeqCst), 2, "one fetch per job");
    assert_eq!(article.max_concurrent.load(Ordering::SeqCst), 1);
    worker.shutdown();
}

#[test]
fn concurrent_requests_never_overlap_passes_or_refetch() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(30));
    for index in 0..3 {
        fixture.capture(&format!("{}/{index}", article.url));
    }
    let trigger = fixture.trigger();
    let worker =
        ExtractionWorker::start(Arc::clone(&fixture.store), WORKER_INTERVAL, trigger.clone())
            .expect("start worker");

    let handles: Vec<_> = (0..2)
        .map(|_| {
            let trigger = trigger.clone();
            let store = Arc::clone(&fixture.store);
            thread::spawn(move || trigger.run_until_idle(&store).expect("run"))
        })
        .collect();
    for handle in handles {
        handle.join().expect("join");
    }

    assert_eq!(article.hits.load(Ordering::SeqCst), 3);
    assert_eq!(article.max_concurrent.load(Ordering::SeqCst), 1);
    worker.shutdown();
}

#[test]
fn run_until_idle_reports_a_failing_fetch_as_a_retry() {
    let fixture = Fixture::new();
    let id = fixture.capture("http://127.0.0.1:1/unreachable");
    let trigger = fixture.trigger();
    let worker =
        ExtractionWorker::start(Arc::clone(&fixture.store), WORKER_INTERVAL, trigger.clone())
            .expect("start worker");

    let report = trigger.run_until_idle(&fixture.store).expect("run");

    assert_eq!(report.processed, 1);
    assert_eq!(report.retried + report.dead, 1);
    assert_ne!(
        extraction_status(&fixture.store, id),
        lestuds_core::ExtractionStatus::Ok
    );
    worker.shutdown();
}

#[test]
fn run_until_idle_without_a_loop_drains_inline_and_announces_it() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(0));
    let id = fixture.capture(&format!("{}/article", article.url));
    let mut events = fixture.events.subscribe();

    let report = fixture
        .trigger()
        .run_until_idle(&fixture.store)
        .expect("fallback run");

    assert_eq!(report.succeeded, 1);
    assert_eq!(
        extraction_status(&fixture.store, id),
        lestuds_core::ExtractionStatus::Ok
    );
    assert!(matches!(
        events.try_recv(),
        Ok(event) if event.kind == ChangeKind::Extracted
    ));
}

#[test]
fn run_until_idle_falls_back_when_the_loop_has_stopped() {
    let fixture = Fixture::new();
    let article = ArticleServer::start(Duration::from_millis(0));
    let trigger = fixture.trigger();
    let worker =
        ExtractionWorker::start(Arc::clone(&fixture.store), WORKER_INTERVAL, trigger.clone())
            .expect("start worker");
    worker.shutdown();
    // Captured after the loop stopped, so only the fallback can extract it.
    let id = fixture.capture(&format!("{}/article", article.url));

    let report = trigger
        .run_until_idle(&fixture.store)
        .expect("fallback run");

    assert_eq!(report.succeeded, 1);
    assert_eq!(
        extraction_status(&fixture.store, id),
        lestuds_core::ExtractionStatus::Ok
    );
}
