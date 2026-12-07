//! Shared harness for the `app` reducer tests: a deterministic runner over `AppState`.
//!
//! It owns a temp home, a fixed clock and a fake calendar. Jobs are queued, never run
//! implicitly, so a test decides when (and in which order) each `Done` reaches the reducer.

// Each test binary uses a different slice of this module.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use lestuds_desktop::app::{
    AppDeps, AppState, Command, Effect, Event, Job, JobLabel, KeyInput, Output, Tick, Timer,
};
use lestuds_desktop::calendar::{BusyInterval, CalendarAccess, CalendarError, CalendarProvider};
use lestuds_desktop::BackupClock;
use lestuds_store::config::Config;
use tempfile::TempDir;
use time::OffsetDateTime;
use tiny_http::{Header, Response, Server};

/// 2026-12-04 10:00:00 UTC.
const FIXED_NOW: i64 = 1_796_378_400;

const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>The Bench Ranks</title>
</head>
<body>
  <article>
    <h1>The Bench Ranks</h1>
    <p>The bench ranks by the shape of the moment, not by the size of the audience.</p>
    <p>This second paragraph carries enough words to produce a sensible reading estimate.</p>
  </article>
</body>
</html>"#;

pub fn start_article_server() -> (String, Arc<Server>, thread::JoinHandle<()>) {
    let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
    let url = format!("http://{}", server.server_addr());
    let cloned = Arc::clone(&server);
    let handle = thread::spawn(move || {
        while let Ok(request) = cloned.recv() {
            let content_type =
                Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                    .expect("content type header");
            let _ = request
                .respond(Response::from_string(ARTICLE.to_string()).with_header(content_type));
        }
    });
    (url, server, handle)
}

/// A loopback server whose page for each path has that path in its title, an
/// `og:description`, and enough text for a reading estimate. Counts every request.
pub fn start_page_server() -> (
    String,
    Arc<Server>,
    thread::JoinHandle<()>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
    let url = format!("http://{}", server.server_addr());
    let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (cloned, counted) = (Arc::clone(&server), Arc::clone(&hits));
    let handle = thread::spawn(move || {
        while let Ok(request) = cloned.recv() {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let path = request.url().to_owned();
            let body = format!(
                r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>Page {path}</title>
<meta property="og:description" content="About {path}"></head><body><article>
<h1>Page {path}</h1><p>{}</p></article></body></html>"#,
                "A sentence with several words in it. ".repeat(40)
            );
            let content_type =
                Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                    .expect("content type header");
            let _ = request.respond(Response::from_string(body).with_header(content_type));
        }
    });
    (url, server, handle, hits)
}

pub fn stop_server(server: &Server, handle: thread::JoinHandle<()>) {
    server.unblock();
    handle.join().expect("server thread joins");
}

pub fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(FIXED_NOW).expect("fixed timestamp")
}

/// A calendar whose access and busy blocks a test can change.
pub struct FakeCalendar {
    access: Mutex<CalendarAccess>,
    busy: Mutex<Vec<BusyInterval>>,
}

impl FakeCalendar {
    pub const fn new(access: CalendarAccess) -> Self {
        Self {
            access: Mutex::new(access),
            busy: Mutex::new(Vec::new()),
        }
    }

    pub fn set_access(&self, access: CalendarAccess) {
        *self.access.lock().unwrap_or_else(PoisonError::into_inner) = access;
    }

    pub fn set_busy(&self, busy: Vec<BusyInterval>) {
        *self.busy.lock().unwrap_or_else(PoisonError::into_inner) = busy;
    }
}

impl CalendarProvider for FakeCalendar {
    fn access(&self) -> CalendarAccess {
        *self.access.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn request_access(&self) -> CalendarAccess {
        self.access()
    }

    fn busy(
        &self,
        _from: OffsetDateTime,
        _to: OffsetDateTime,
    ) -> Result<Vec<BusyInterval>, CalendarError> {
        match self.access() {
            CalendarAccess::Granted => Ok(self
                .busy
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()),
            other => Err(CalendarError::NotGranted(other)),
        }
    }
}

/// A backup clock that never moves.
pub struct FixedClock(pub OffsetDateTime);

impl BackupClock for FixedClock {
    fn now(&self) -> OffsetDateTime {
        self.0
    }
}

/// Dependencies over `home` with the fake calendar and the fixed clock.
pub fn deps(home: &Path, calendar: Arc<FakeCalendar>) -> AppDeps {
    AppDeps {
        home: home.to_path_buf(),
        calendar,
        backup_clock: Arc::new(FixedClock(fixed_now())),
        opener: Arc::new(|_| Ok(())),
    }
}

pub struct Harness {
    pub state: AppState,
    pub pending: VecDeque<Job>,
    pub timers: Vec<Timer>,
    pub effects: Vec<Effect>,
    pub now: OffsetDateTime,
    pub home: PathBuf,
    pub calendar: Arc<FakeCalendar>,
    _dir: TempDir,
}

/// A temp home with `config.port = 0`, an unavailable calendar and a fixed clock.
pub fn harness() -> Harness {
    harness_with(|_| {})
}

/// Like [`harness`], with `setup` run on the home before the app opens.
pub fn harness_with(setup: impl FnOnce(&Path)) -> Harness {
    harness_with_deps(setup, |_| {})
}

/// Like [`harness_with`], also letting `tweak` replace injected dependencies.
pub fn harness_with_deps(setup: impl FnOnce(&Path), tweak: impl FnOnce(&mut AppDeps)) -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    let mut config = Config::load(&home).expect("config");
    config.port = 0;
    config.save(&home).expect("save config");
    setup(&home);
    let calendar = Arc::new(FakeCalendar::new(CalendarAccess::Unavailable));
    let now = fixed_now();
    let mut app_deps = deps(&home, Arc::clone(&calendar));
    tweak(&mut app_deps);
    let (state, output) = AppState::open(app_deps, now).expect("app opens");
    let mut harness = Harness {
        state,
        pending: VecDeque::new(),
        timers: Vec::new(),
        effects: Vec::new(),
        now,
        home,
        calendar,
        _dir: dir,
    };
    harness.absorb(output);
    harness
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.state.shutdown(self.now);
    }
}

impl Harness {
    fn absorb(&mut self, output: Output) {
        self.pending.extend(output.jobs);
        self.timers.extend(output.timers);
        self.effects.extend(output.effects);
    }

    /// Handle `command`, queue its jobs without running them, and return their labels.
    pub fn send(&mut self, command: Command) -> Vec<JobLabel> {
        let output = self.state.handle(Event::Command(command), self.now);
        let labels = output.jobs.iter().map(|job| job.label).collect();
        self.absorb(output);
        labels
    }

    /// Handle `command`, then run jobs until none are left.
    pub fn send_and_settle(&mut self, command: Command) {
        self.send(command);
        self.settle();
    }

    /// Run queued jobs first to last, feeding each result back, until none remain.
    pub fn settle(&mut self) {
        while let Some(job) = self.pending.pop_front() {
            let done = job.run();
            let output = self.state.handle(Event::Done(done), self.now);
            self.absorb(output);
        }
    }

    /// Deliver a timer tick, then settle.
    pub fn fire(&mut self, tick: Tick) {
        let output = self.state.handle(Event::Tick(tick), self.now);
        self.absorb(output);
        self.settle();
    }

    /// A key with no modifiers.
    pub fn key(&mut self, key: &str) {
        self.send_and_settle(Command::Key(KeyInput {
            key: key.to_owned(),
            modifiers: lestuds_desktop::app::command::Modifiers::default(),
            repeat: false,
        }));
    }

    pub fn advance(&mut self, by: time::Duration) {
        self.now += by;
    }

    pub fn labels(&self) -> Vec<JobLabel> {
        self.pending.iter().map(|job| job.label).collect()
    }
}
