//! The extraction worker thread.
//!
//! It runs only the jobs in this database's queue, which are the ones this device
//! enqueued (a record that arrives through sync never queues a job on the receiving
//! device). One job per pass, as the desktop's loop does. After a pass that processed a
//! job it calls the change callback and goes again at once; with nothing due it sleeps
//! until woken or [`POLL`] passes. While the host says the app is inactive it starts no new
//! job, so no write is in flight when iOS suspends the process.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use lestuds_core::SystemClock;
use lestuds_extract::{run_worker, HttpFetcher};
use lestuds_store::Store;

use crate::notify::Notifier;

/// How long the worker sleeps when no job is due and nothing wakes it.
pub const POLL: Duration = Duration::from_secs(5);

/// How long [`Worker::stop`] waits for a job in flight before it lets go of the thread.
pub const STOP_GRACE: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Signal {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    stop: bool,
    wake: bool,
    finished: bool,
    activity: Activity,
}

/// Whether the app is in the foreground. A background worker starts no job.
#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Activity {
    #[default]
    Foreground,
    Background,
}

impl Signal {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Worker {
    signal: Arc<Signal>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    /// Start the thread. A thread the OS refuses to start leaves a worker that never runs
    /// jobs; extraction then waits for the next launch.
    pub fn start(store: Arc<Store>, notifier: Arc<Notifier>) -> Self {
        let signal = Arc::new(Signal::default());
        let thread_signal = Arc::clone(&signal);
        let handle = std::thread::Builder::new()
            .name("lestuds-extract".to_owned())
            .spawn(move || {
                run(&store, &notifier, &thread_signal);
                let mut state = thread_signal.lock();
                state.finished = true;
                drop(state);
                thread_signal.changed.notify_all();
            })
            .ok();
        Self { signal, handle }
    }

    /// Run due jobs now instead of at the next poll.
    pub fn wake(&self) {
        self.signal.lock().wake = true;
        self.signal.changed.notify_all();
    }

    /// Tell the worker whether the app is active. An inactive worker finishes the job in
    /// flight and starts no other; becoming active again runs due jobs at once.
    pub fn set_active(&self, active: bool) {
        {
            let mut state = self.signal.lock();
            state.activity = if active {
                Activity::Foreground
            } else {
                Activity::Background
            };
            state.wake |= active;
        }
        self.signal.changed.notify_all();
    }

    /// Ask the thread to end and wait for a job in flight, up to [`STOP_GRACE`]. A job still
    /// running after that finishes on its own; it can no longer reach the callback.
    #[allow(clippy::significant_drop_tightening)]
    pub fn stop(&mut self) {
        {
            let mut state = self.signal.lock();
            state.stop = true;
        }
        self.signal.changed.notify_all();
        let Some(handle) = self.handle.take() else {
            return;
        };
        let state = self.signal.lock();
        let finished = self
            .signal
            .changed
            .wait_timeout_while(state, STOP_GRACE, |state| !state.finished)
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .finished;
        if finished {
            let _ = handle.join();
        }
        // Otherwise the handle is dropped, which detaches the thread.
    }
}

fn run(store: &Store, notifier: &Notifier, signal: &Signal) {
    loop {
        {
            let mut state = signal.lock();
            while state.activity == Activity::Background && !state.stop {
                state = signal
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if state.stop {
                return;
            }
        }
        let pass = catch_unwind(AssertUnwindSafe(|| {
            run_worker(store, &HttpFetcher, &SystemClock, 1)
        }));
        if let Ok(Ok(report)) = &pass {
            if report.processed > 0 {
                if !signal.lock().stop {
                    notifier.fire();
                }
                continue;
            }
        }
        // Idle, or the pass failed: wait before looking again.
        let mut state = signal.lock();
        if state.stop {
            return;
        }
        if !state.wake {
            state = signal
                .changed
                .wait_timeout_while(state, POLL, |state| !state.stop && !state.wake)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        state.wake = false;
    }
}
