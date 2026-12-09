//! The threads around the reducer.
//!
//! One core thread owns [`AppState`]. A fixed worker pool runs [`Job`]s and
//! sends each [`Done`] back; a timer thread delivers [`Tick`]s. The core thread
//! blocks on its inbox, drains whatever else is queued, and builds one
//! [`ViewState`] for the whole batch, so a burst of commands costs one push.
//! A push whose JSON equals the last one, with no effects, is not delivered.
//!
//! Nothing on the caller's thread waits on SQLite or on running jobs: `stop`
//! waits at most [`STOP_GRACE`] for the core's final flush and then returns,
//! and worker threads are never joined.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lestuds_store::config::Channel;
use lestuds_store::paths;
use time::OffsetDateTime;

use super::command::Command;
use super::event::{Done, Event, Tick};
use super::job::Job;
use super::view_state::{Effect, Push, ViewState};
use super::{AppDeps, AppState, Output, Timer};

/// Worker threads blocking work runs on.
pub const WORKERS: usize = 4;
/// How often a newly due daily backup is looked for.
pub const BACKUP_PROBE: Duration = Duration::from_secs(60);
/// How often one running section command is polled.
pub const RUN_POLL: Duration = Duration::from_millis(200);
/// How long a running section command is polled before giving up.
pub const RUN_POLL_DEADLINE: time::Duration = time::Duration::seconds(600);
/// The most inbox messages one pushed frame may cover.
pub const MAX_BATCH: usize = 256;
/// How long `stop` waits for the core's final flush before returning anyway.
pub const STOP_GRACE: Duration = Duration::from_secs(3);

/// Receives each pushed JSON document. It must not block.
pub type PushSink = Box<dyn Fn(String) + Send>;

/// The sink, shared so a failed thread spawn can still report through it.
type Shared = Arc<Mutex<PushSink>>;

type Body = Box<dyn FnOnce() + Send>;
type SpawnFn = fn(String, Body) -> io::Result<JoinHandle<()>>;
type EncodeFn = fn(&Push) -> Result<String, serde_json::Error>;

fn os_spawn(name: String, body: Body) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().name(name).spawn(body)
}

fn encode(push: &Push) -> Result<String, serde_json::Error> {
    serde_json::to_string(push)
}

enum CoreMsg {
    /// Command JSON, parsed on the core thread so `send` never blocks.
    Json(String),
    Event(Event),
    Stop,
}

struct TimerRequest {
    at: Instant,
    tick: Tick,
}

struct Pending {
    at: Instant,
    seq: u64,
    tick: Tick,
}

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.seq == other.seq
    }
}

impl Eq for Pending {}

impl PartialOrd for Pending {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Pending {
    /// Reversed so the earliest deadline is the heap's maximum.
    fn cmp(&self, other: &Self) -> Ordering {
        other.at.cmp(&self.at).then(other.seq.cmp(&self.seq))
    }
}

/// The running core: its thread and the way in.
pub struct AppCore {
    sender: mpsc::Sender<CoreMsg>,
    thread: Option<JoinHandle<()>>,
    /// Disconnects once the core has flushed and shut down.
    closed: mpsc::Receiver<()>,
    grace: Duration,
}

impl AppCore {
    /// Start for production: resolve the home (an explicit `home` wins, then
    /// `LESTUDS_HOME`), refuse a channel the build does not match, and open on the core thread.
    #[must_use]
    pub fn start(home: Option<PathBuf>, channel: Option<String>, sink: PushSink) -> Self {
        Self::start_with(
            move || {
                if let Some(name) = channel {
                    if Channel::parse(Some(&name)) != Channel::current() {
                        return Err(format!("this build is not the {name} channel of Lestuds"));
                    }
                }
                let home = match home {
                    Some(home) => home,
                    None => paths::resolve_home().map_err(|error| error.to_string())?,
                };
                Ok(AppDeps::production(home))
            },
            sink,
        )
    }

    /// Start with dependencies built on the core thread; tests inject fakes here.
    #[must_use]
    pub fn start_with(
        deps_factory: impl FnOnce() -> Result<AppDeps, String> + Send + 'static,
        sink: PushSink,
    ) -> Self {
        Self::start_configured(deps_factory, sink, os_spawn, STOP_GRACE)
    }

    fn start_configured(
        deps_factory: impl FnOnce() -> Result<AppDeps, String> + Send + 'static,
        sink: PushSink,
        spawn: SpawnFn,
        grace: Duration,
    ) -> Self {
        let sink: Shared = Arc::new(Mutex::new(sink));
        let (sender, inbox) = mpsc::channel();
        let (closed_sender, closed) = mpsc::channel::<()>();
        let core_sender = sender.clone();
        let core_sink = Arc::clone(&sink);
        let thread = match spawn(
            "lestuds-core".to_owned(),
            Box::new(move || {
                core_main(
                    deps_factory,
                    &core_sink,
                    &inbox,
                    &core_sender,
                    spawn,
                    closed_sender,
                );
            }),
        ) {
            Ok(thread) => Some(thread),
            Err(error) => {
                push_fatal(&sink, format!("could not start the core thread: {error}"));
                None
            }
        };
        Self {
            sender,
            thread,
            closed,
            grace,
        }
    }

    /// Queue a command. Never blocks; a payload that does not parse is dropped.
    pub fn send_json(&self, json: String) {
        let _ = self.sender.send(CoreMsg::Json(json));
    }

    /// Ask the core to flush and shut down, waiting at most [`STOP_GRACE`].
    ///
    /// After the grace the core is left to finish on its own and `stop` returns
    /// without joining it; running jobs are never waited for. The core may then
    /// still be inside its final flush (reader progress, API shutdown): if the
    /// process exits before that completes, the flush is abandoned silently.
    pub fn stop(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        let _ = self.sender.send(CoreMsg::Stop);
        // Nothing is ever sent on `closed`: the core drops its end once it has
        // flushed, which is what ends this wait.
        match self.closed.recv_timeout(self.grace) {
            Err(RecvTimeoutError::Timeout) => drop(thread),
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
            }
        }
    }
}

impl Drop for AppCore {
    fn drop(&mut self) {
        self.finish();
    }
}

fn push_to(sink: &Shared, json: String) {
    let sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
    (*sink)(json);
}

/// What the front end is told when a handler panics on the core thread. It carries no
/// panic payload, which could hold a token or user text.
const CORE_PANIC_MESSAGE: &str = "The core stopped unexpectedly. Restart Lestuds.";

/// Run one core-thread handler. A panic is caught and answered with a fatal push, so the
/// UI never freezes silently on a dead core; `None` means the core must stop.
fn guarded<T>(sink: &Shared, body: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(body))
        .map_err(|_| push_fatal(sink, CORE_PANIC_MESSAGE.to_owned()))
        .ok()
}

fn push_fatal(sink: &Shared, message: String) {
    if let Ok(json) = serde_json::to_string(&Push::Fatal { message }) {
        push_to(sink, json);
    }
}

/// The first message and whatever else is already queued, up to [`MAX_BATCH`].
fn take_batch(first: CoreMsg, inbox: &mpsc::Receiver<CoreMsg>) -> Vec<CoreMsg> {
    let mut batch = vec![first];
    batch.extend(std::iter::from_fn(|| inbox.try_recv().ok()).take(MAX_BATCH - 1));
    batch
}

/// Push `view` with `effects`, unless it repeats the last frame and carries none.
///
/// A frame that cannot be encoded is not delivered, but its effects are kept in
/// `carried` for the next one.
fn deliver(
    sink: &Shared,
    last: &mut Option<String>,
    carried: &mut Vec<Effect>,
    view: ViewState,
    effects: Vec<Effect>,
    encode: EncodeFn,
) {
    let has_effects = !effects.is_empty();
    let push = Push::State {
        state: view,
        effects,
    };
    match encode(&push) {
        Ok(json) => {
            if has_effects || last.as_deref() != Some(json.as_str()) {
                push_to(sink, json.clone());
                *last = Some(json);
            }
        }
        Err(_) => {
            if let Push::State { effects, .. } = push {
                *carried = effects;
            }
        }
    }
}

/// Flush on the way out. A panic here must not unwind past the `closed` hand-off, so it is
/// caught; after a panic elsewhere the state may be inconsistent but the flush is still tried.
fn shutdown_state(state: &mut AppState) -> Result<(), crate::DesktopError> {
    catch_unwind(AssertUnwindSafe(|| {
        state.shutdown(OffsetDateTime::now_utc())
    }))
    .unwrap_or(Ok(()))
}

fn report_shutdown_error(error: &crate::DesktopError) {
    // No frame is pushed once stopping, so stderr is the only sink that
    // survives teardown. The message carries no token or push JSON.
    #[allow(clippy::print_stderr)]
    {
        eprintln!("lestuds: could not save reading progress on close: {error}");
    }
}

/// The forwarding threads wake the core through its own queue; no timer polls.
fn core_wake(core_sender: &mpsc::Sender<CoreMsg>) -> crate::server::Wake {
    let sender = core_sender.clone();
    Arc::new(move || {
        let _ = sender.send(CoreMsg::Event(Event::Tick(Tick::ChangePoll)));
    })
}

fn core_main(
    deps_factory: impl FnOnce() -> Result<AppDeps, String>,
    sink: &Shared,
    inbox: &mpsc::Receiver<CoreMsg>,
    core_sender: &mpsc::Sender<CoreMsg>,
    spawn: SpawnFn,
    closed: mpsc::Sender<()>,
) {
    let deps = match deps_factory() {
        Ok(deps) => deps,
        Err(message) => return push_fatal(sink, message),
    };
    let (mut state, startup) =
        match AppState::open_with_wake(deps, OffsetDateTime::now_utc(), core_wake(core_sender)) {
            Ok(opened) => opened,
            Err(error) => return push_fatal(sink, error.to_string()),
        };
    let (jobs, job_inbox) = mpsc::channel::<Job>();
    let (timers, timer_inbox) = mpsc::channel::<TimerRequest>();
    let job_inbox = Arc::new(Mutex::new(job_inbox));
    let mut workers = 0_usize;
    for index in 0..WORKERS {
        let job_inbox = Arc::clone(&job_inbox);
        let done_sender = core_sender.clone();
        // Threads are detached: nothing joins a worker that may be in a long job.
        let spawned = spawn(
            format!("lestuds-worker-{index}"),
            Box::new(move || worker_main(&job_inbox, &done_sender)),
        );
        workers += usize::from(spawned.is_ok());
    }
    let timer_sender = core_sender.clone();
    let timer_thread = spawn(
        "lestuds-timers".to_owned(),
        Box::new(move || timer_main(&timer_inbox, &timer_sender)),
    );
    if workers == 0 || timer_thread.is_err() {
        push_fatal(
            sink,
            "could not start the background threads this app needs".to_owned(),
        );
        let _ = state.shutdown(OffsetDateTime::now_utc());
        return;
    }

    let mut last: Option<String> = None;
    let mut carried: Vec<Effect> = Vec::new();
    let mut pending = Some(startup);
    let mut stopping = false;
    while !stopping {
        let mut changed = false;
        let mut effects = std::mem::take(&mut carried);
        let mut route = |output: Output| {
            changed |= output.changed;
            effects.extend(output.effects);
            for job in output.jobs {
                let _ = jobs.send(job);
            }
            for Timer { after, tick } in output.timers {
                let _ = timers.send(TimerRequest {
                    at: Instant::now() + after,
                    tick,
                });
            }
        };
        if let Some(startup) = pending.take() {
            route(startup);
        } else {
            let Ok(first) = inbox.recv() else {
                break;
            };
            // Drain the rest of the burst so it costs one push.
            for message in take_batch(first, inbox) {
                let event = match message {
                    CoreMsg::Json(json) => match serde_json::from_str::<Command>(&json) {
                        Ok(command) => Event::Command(command),
                        Err(_) => continue,
                    },
                    CoreMsg::Event(event) => event,
                    CoreMsg::Stop => {
                        stopping = true;
                        break;
                    }
                };
                let Some(output) = guarded(sink, || state.handle(event, OffsetDateTime::now_utc()))
                else {
                    stopping = true;
                    break;
                };
                route(output);
            }
        }
        if stopping {
            carried = effects;
            continue;
        }
        if !changed && effects.is_empty() {
            continue;
        }
        let Some(view) = guarded(sink, || state.view_state()) else {
            break;
        };
        deliver(sink, &mut last, &mut carried, view, effects, encode);
    }
    if let Err(error) = shutdown_state(&mut state) {
        report_shutdown_error(&error);
    }
    // The flush is done: let `stop` return. Workers and timers are detached and
    // exit when their channels close; a worker in a long job is not waited for.
    drop(closed);
    drop(jobs);
    drop(timers);
}

fn worker_main(jobs: &Mutex<mpsc::Receiver<Job>>, done: &mpsc::Sender<CoreMsg>) {
    // One current-thread runtime per worker (R17). Without one, async jobs
    // cannot run, but blocking jobs still can, so a failure is not fatal here.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    loop {
        let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).recv();
        let Ok(job) = job else {
            break;
        };
        let label = job.label;
        // A panicking job must still answer, or the state waiting on it sticks.
        let result = catch_unwind(AssertUnwindSafe(|| match &runtime {
            Ok(runtime) => job.run_in(runtime),
            Err(_) => job.run(),
        }))
        .unwrap_or_else(|_| Done::panicked(label));
        if done.send(CoreMsg::Event(Event::Done(result))).is_err() {
            break;
        }
    }
}

fn timer_main(requests: &mpsc::Receiver<TimerRequest>, core: &mpsc::Sender<CoreMsg>) {
    let mut heap = BinaryHeap::new();
    let mut seq = 0_u64;
    loop {
        let now = Instant::now();
        while heap.peek().is_some_and(|next: &Pending| next.at <= now) {
            if let Some(due) = heap.pop() {
                if core.send(CoreMsg::Event(Event::Tick(due.tick))).is_err() {
                    return;
                }
            }
        }
        let received = heap.peek().map_or_else(
            || requests.recv().map_err(|_| RecvTimeoutError::Disconnected),
            |next| requests.recv_timeout(next.at.saturating_duration_since(now)),
        );
        match received {
            Ok(request) => {
                seq += 1;
                heap.push(Pending {
                    at: request.at,
                    seq,
                    tick: request.tick,
                });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod tests {
    use std::io;

    use serde_json::Value;

    use super::*;
    use crate::app::event::Done;
    use crate::app::job::JobLabel;
    use crate::app::view_state::Effect;
    use crate::calendar::{BusyInterval, CalendarAccess, CalendarError, CalendarProvider};
    use crate::SystemBackupClock;

    struct NoCalendar;

    impl CalendarProvider for NoCalendar {
        fn access(&self) -> CalendarAccess {
            CalendarAccess::Unavailable
        }
        fn request_access(&self) -> CalendarAccess {
            CalendarAccess::Unavailable
        }
        fn busy(
            &self,
            _from: OffsetDateTime,
            _to: OffsetDateTime,
        ) -> Result<Vec<BusyInterval>, CalendarError> {
            Err(CalendarError::NotGranted(CalendarAccess::Unavailable))
        }
    }

    fn deps_in(home: &std::path::Path) -> AppDeps {
        let mut config = lestuds_store::config::Config::load(home).unwrap();
        config.port = 0;
        config.save(home).unwrap();
        AppDeps {
            home: home.to_path_buf(),
            calendar: Arc::new(NoCalendar),
            backup_clock: Arc::new(SystemBackupClock),
            opener: crate::app::flow_services::system_opener(),
        }
    }

    fn collecting_sink() -> (PushSink, mpsc::Receiver<String>) {
        let (sender, receiver) = mpsc::channel();
        (
            Box::new(move |json| {
                let _ = sender.send(json);
            }),
            receiver,
        )
    }

    fn json(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[allow(clippy::needless_pass_by_value)]
    fn fail_core(name: String, _body: Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> {
        assert_eq!(name, "lestuds-core");
        Err(io::Error::other("no threads"))
    }

    fn fail_workers(name: String, body: Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> {
        if name.starts_with("lestuds-worker") {
            return Err(io::Error::other("no threads"));
        }
        os_spawn(name, body)
    }

    fn fail_timers(name: String, body: Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> {
        if name == "lestuds-timers" {
            return Err(io::Error::other("no threads"));
        }
        os_spawn(name, body)
    }

    fn fail_one_worker(name: String, body: Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> {
        if name == "lestuds-worker-0" {
            return Err(io::Error::other("no threads"));
        }
        os_spawn(name, body)
    }

    #[test]
    fn core_thread_spawn_failure_is_a_fatal_push() {
        let (sink, pushes) = collecting_sink();
        let core = AppCore::start_configured(
            || Err("unreachable".to_owned()),
            sink,
            fail_core,
            STOP_GRACE,
        );
        let push = json(&pushes.recv_timeout(Duration::from_secs(5)).unwrap());
        assert_eq!(push["kind"], "fatal");
        assert!(push["message"].as_str().unwrap().contains("no threads"));
        core.stop();
    }

    #[test]
    fn no_workers_is_a_fatal_push() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let (sink, pushes) = collecting_sink();
        let core =
            AppCore::start_configured(move || Ok(deps_in(&home)), sink, fail_workers, STOP_GRACE);
        let push = json(&pushes.recv_timeout(Duration::from_secs(10)).unwrap());
        assert_eq!(push["kind"], "fatal", "{push}");
        core.stop();
    }

    #[test]
    fn no_timer_thread_is_a_fatal_push() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let (sink, pushes) = collecting_sink();
        let core =
            AppCore::start_configured(move || Ok(deps_in(&home)), sink, fail_timers, STOP_GRACE);
        let push = json(&pushes.recv_timeout(Duration::from_secs(10)).unwrap());
        assert_eq!(push["kind"], "fatal", "{push}");
        core.stop();
    }

    #[test]
    fn one_missing_worker_is_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let (sink, pushes) = collecting_sink();
        let core = AppCore::start_configured(
            move || Ok(deps_in(&home)),
            sink,
            fail_one_worker,
            STOP_GRACE,
        );
        let push = json(&pushes.recv_timeout(Duration::from_secs(10)).unwrap());
        assert_eq!(push["kind"], "state", "{push}");
        core.stop();
    }

    #[test]
    fn a_panicking_job_still_sends_its_done() {
        let (jobs, job_inbox) = mpsc::channel();
        let (done, done_inbox) = mpsc::channel();
        let job_inbox = Mutex::new(job_inbox);
        jobs.send(Job::new(JobLabel::BackupDaily, || {
            panic!("job blew up");
        }))
        .unwrap();
        jobs.send(Job::new(JobLabel::Refresh, || {
            Done::new(JobLabel::Refresh, |_, _| Output::default())
        }))
        .unwrap();
        drop(jobs);
        worker_main(&job_inbox, &done);
        let labels: Vec<JobLabel> = done_inbox
            .try_iter()
            .map(|message| match message {
                CoreMsg::Event(Event::Done(done)) => done.label,
                _ => panic!("only Done events expected"),
            })
            .collect();
        assert_eq!(labels, vec![JobLabel::BackupDaily, JobLabel::Refresh]);
    }

    #[test]
    fn batches_are_capped() {
        let (sender, inbox) = mpsc::channel();
        for index in 0..600 {
            sender.send(CoreMsg::Json(index.to_string())).unwrap();
        }
        let first = inbox.recv().unwrap();
        assert_eq!(take_batch(first, &inbox).len(), MAX_BATCH);
        assert_eq!(inbox.try_iter().count(), 600 - MAX_BATCH);
    }

    fn open_view() -> (tempfile::TempDir, super::super::view_state::ViewState) {
        let dir = tempfile::tempdir().unwrap();
        let (mut state, _) =
            AppState::open(deps_in(dir.path()), OffsetDateTime::now_utc()).unwrap();
        let view = state.view_state();
        let _ = state.shutdown(OffsetDateTime::now_utc());
        (dir, view)
    }

    fn failing_encode(_push: &Push) -> Result<String, serde_json::Error> {
        Err(serde::ser::Error::custom("cannot encode"))
    }

    #[test]
    fn effects_survive_a_serialisation_failure() {
        let (_dir, view) = open_view();
        let (sink, pushes) = collecting_sink();
        let sink: Shared = Arc::new(Mutex::new(sink));
        let mut last = None;
        let mut carried = Vec::new();
        let copy = Effect::CopyText {
            text: "token".to_owned(),
        };
        deliver(
            &sink,
            &mut last,
            &mut carried,
            view.clone(),
            vec![copy.clone()],
            failing_encode,
        );
        assert!(pushes.try_recv().is_err(), "nothing was delivered");
        assert_eq!(carried, vec![copy]);

        let effects = std::mem::take(&mut carried);
        deliver(&sink, &mut last, &mut carried, view, effects, |push| {
            serde_json::to_string(push)
        });
        let push = json(&pushes.try_recv().unwrap());
        assert_eq!(push["effects"][0]["type"], "copyText");
        assert_eq!(carried, Vec::<Effect>::new());
    }

    #[test]
    fn a_panic_on_the_core_thread_is_a_fatal_push_without_the_payload() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let (sink, pushes) = collecting_sink();
        let core =
            AppCore::start_configured(move || Ok(deps_in(&home)), sink, os_spawn, STOP_GRACE);
        let first = json(&pushes.recv_timeout(Duration::from_secs(10)).unwrap());
        assert_eq!(first["kind"], "state", "{first}");
        // A completion whose apply step panics runs inside `state.handle` on the core thread.
        core.sender
            .send(CoreMsg::Event(Event::Done(Done::new(
                JobLabel::Refresh,
                |_, _| panic!("secret-token-123"),
            ))))
            .unwrap();
        let push = pushes.recv_timeout(Duration::from_secs(10)).unwrap();
        let value = json(&push);
        assert_eq!(value["kind"], "fatal", "{value}");
        assert!(!push.contains("secret-token-123"), "{push}");
        let started = Instant::now();
        core.stop();
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn stop_returns_after_the_grace_when_the_core_is_stuck() {
        let (sink, _pushes) = collecting_sink();
        let core = AppCore::start_configured(
            || {
                thread::sleep(Duration::from_millis(1500));
                Err("late".to_owned())
            },
            sink,
            os_spawn,
            Duration::from_millis(100),
        );
        let started = Instant::now();
        core.stop();
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "{:?}",
            started.elapsed()
        );
    }
}
