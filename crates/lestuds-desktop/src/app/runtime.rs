//! The threads around the reducer.
//!
//! One core thread owns [`AppState`]. A fixed worker pool runs [`Job`]s and
//! sends each [`Done`] back; a timer thread delivers [`Tick`]s. The core thread
//! blocks on its inbox, drains whatever else is queued, and builds one
//! [`ViewState`] for the whole batch, so a burst of commands costs one push.
//! A push whose JSON equals the last one, with no effects, is not delivered.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use lestuds_store::config::Channel;
use lestuds_store::paths;
use time::OffsetDateTime;

use super::command::Command;
use super::event::{Event, Tick};
use super::job::Job;
use super::view_state::Push;
use super::{AppDeps, AppState, Output, Timer};

/// Worker threads blocking work runs on.
pub const WORKERS: usize = 4;
/// How often the change and pairing inboxes are drained.
pub const CHANGE_POLL: Duration = Duration::from_millis(100);
/// How often a newly due daily backup is looked for.
pub const BACKUP_PROBE: Duration = Duration::from_secs(60);
/// How often one running section command is polled.
pub const RUN_POLL: Duration = Duration::from_millis(200);
/// How long a running section command is polled before giving up.
pub const RUN_POLL_DEADLINE: time::Duration = time::Duration::seconds(600);

/// Receives each pushed JSON document. It must not block.
pub type PushSink = Box<dyn Fn(String) + Send>;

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
        let (sender, inbox) = mpsc::channel();
        let core_sender = sender.clone();
        let thread = thread::Builder::new()
            .name("lestuds-core".to_owned())
            .spawn(move || core_main(deps_factory, &sink, &inbox, &core_sender))
            .ok();
        Self { sender, thread }
    }

    /// Queue a command. Never blocks; a payload that does not parse is dropped.
    pub fn send_json(&self, json: String) {
        let _ = self.sender.send(CoreMsg::Json(json));
    }

    /// Flush, shut the hosted API down and join the core thread.
    pub fn stop(mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        let _ = self.sender.send(CoreMsg::Stop);
        let _ = thread.join();
    }
}

impl Drop for AppCore {
    fn drop(&mut self) {
        self.finish();
    }
}

fn push_fatal(sink: &PushSink, message: String) {
    if let Ok(json) = serde_json::to_string(&Push::Fatal { message }) {
        sink(json);
    }
}

fn core_main(
    deps_factory: impl FnOnce() -> Result<AppDeps, String>,
    sink: &PushSink,
    inbox: &mpsc::Receiver<CoreMsg>,
    core_sender: &mpsc::Sender<CoreMsg>,
) {
    let deps = match deps_factory() {
        Ok(deps) => deps,
        Err(message) => return push_fatal(sink, message),
    };
    let (mut state, startup) = match AppState::open(deps, OffsetDateTime::now_utc()) {
        Ok(opened) => opened,
        Err(error) => return push_fatal(sink, error.to_string()),
    };
    let (jobs, job_inbox) = mpsc::channel::<Job>();
    let (timers, timer_inbox) = mpsc::channel::<TimerRequest>();
    let job_inbox = Arc::new(Mutex::new(job_inbox));
    let mut threads = Vec::new();
    for index in 0..WORKERS {
        let job_inbox = Arc::clone(&job_inbox);
        let done_sender = core_sender.clone();
        let worker = thread::Builder::new()
            .name(format!("lestuds-worker-{index}"))
            .spawn(move || worker_main(&job_inbox, &done_sender));
        threads.extend(worker.ok());
    }
    let timer_sender = core_sender.clone();
    threads.extend(
        thread::Builder::new()
            .name("lestuds-timers".to_owned())
            .spawn(move || timer_main(&timer_inbox, &timer_sender))
            .ok(),
    );

    let mut last: Option<String> = None;
    let mut pending = Some(startup);
    let mut stopping = false;
    while !stopping {
        let mut changed = false;
        let mut effects = Vec::new();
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
            let batch = std::iter::once(first).chain(std::iter::from_fn(|| inbox.try_recv().ok()));
            for message in batch {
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
                route(state.handle(event, OffsetDateTime::now_utc()));
            }
        }
        if stopping || (!changed && effects.is_empty()) {
            continue;
        }
        let push = Push::State {
            state: state.view_state(),
            effects,
        };
        let Ok(json) = serde_json::to_string(&push) else {
            continue;
        };
        let has_effects = matches!(&push, Push::State { effects, .. } if !effects.is_empty());
        if has_effects || last.as_deref() != Some(json.as_str()) {
            sink(json.clone());
            last = Some(json);
        }
    }
    if let Err(error) = state.shutdown(OffsetDateTime::now_utc()) {
        // No frame is pushed once stopping, so stderr is the only sink that
        // survives teardown. The message carries no token or push JSON.
        #[allow(clippy::print_stderr)]
        {
            eprintln!("lestuds: could not save reading progress on close: {error}");
        }
    }
    drop(jobs);
    drop(timers);
    for thread in threads {
        let _ = thread.join();
    }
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
        let result = match &runtime {
            Ok(runtime) => job.run_in(runtime),
            Err(_) => job.run(),
        };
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
