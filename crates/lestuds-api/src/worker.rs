//! The single-flight extraction loop shared by `lestuds serve` and the app.
//!
//! One pass claims and processes at most one due job. Passes are serialised by a
//! process-wide [`ExtractionGate`] so the loop and the app's manual **Extract**
//! action can never overlap. The loop wakes immediately when a capture notifies
//! it and otherwise polls every [`WORKER_INTERVAL`]. After a pass that processed
//! work it broadcasts [`ChangeKind::Extracted`], which the app turns into a
//! debounced refresh.

use std::{
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread::JoinHandle as StdJoinHandle,
    time::Duration,
};

use lestuds_core::SystemClock;
use lestuds_extract::{run_worker, HttpFetcher, WorkerError, WorkerReport};
use lestuds_store::Store;
use thiserror::Error;
use tokio::{
    sync::{broadcast, watch, Notify},
    task::JoinHandle,
    time,
};

use crate::events::{ChangeEvent, ChangeKind};

/// How long the loop waits between passes when no capture signal arrives.
pub const WORKER_INTERVAL: Duration = Duration::from_secs(2);

/// The process-wide extraction guard.
///
/// The loop and the app's manual extraction both hold this for the whole pass.
/// It is intentionally a plain std mutex: extraction is blocking work performed
/// outside the async runtime.
pub type ExtractionGate = Arc<Mutex<()>>;

/// The handle used to wake a worker loop and publish its change events.
#[derive(Clone)]
pub struct WorkerTrigger {
    notify: Arc<Notify>,
    events: broadcast::Sender<ChangeEvent>,
    gate: ExtractionGate,
}

impl WorkerTrigger {
    /// Build a trigger around an existing gate, event bus and wake signal.
    #[must_use]
    pub const fn new(
        gate: ExtractionGate,
        events: broadcast::Sender<ChangeEvent>,
        notify: Arc<Notify>,
    ) -> Self {
        Self {
            notify,
            events,
            gate,
        }
    }

    /// Wake the loop for an immediate pass.
    pub fn notify(&self) {
        self.notify.notify_one();
    }

    /// The extraction gate shared with manual passes.
    #[must_use]
    pub const fn gate(&self) -> &ExtractionGate {
        &self.gate
    }
}

/// One gated extraction pass over up to `max_jobs` due jobs.
///
/// # Errors
///
/// Returns [`WorkerError::Store`] when a storage operation fails.
pub fn run_worker_gated(
    store: &Store,
    max_jobs: usize,
    gate: &ExtractionGate,
) -> Result<WorkerReport, WorkerError> {
    let _guard = lock_gate(gate);
    run_worker(store, &HttpFetcher, &SystemClock, max_jobs)
}

/// Run the extraction loop until `shutdown` becomes true.
///
/// The returned task processes one job per pass, broadcasts an
/// [`ChangeKind::Extracted`] event when a pass did work, and then waits for the
/// trigger, the interval or shutdown.
#[must_use]
pub fn run_worker_loop(
    store: Arc<Store>,
    interval: Duration,
    mut shutdown: watch::Receiver<bool>,
    trigger: WorkerTrigger,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if *shutdown.borrow() {
                break;
            }

            let pass_store = Arc::clone(&store);
            let pass_gate = Arc::clone(&trigger.gate);
            let pass =
                tokio::task::spawn_blocking(move || run_worker_gated(&pass_store, 1, &pass_gate))
                    .await;

            // DEFERRED: a storage error aborts only this pass and is not surfaced.
            // ChangeEvent carries no error text, so the app has no banner channel
            // for worker-pass failures yet; the next pass retries normally.
            if let Ok(Ok(report)) = pass {
                if report.processed > 0 {
                    let _ = trigger.events.send(ChangeEvent::new(ChangeKind::Extracted));
                }
            }

            if *shutdown.borrow() {
                break;
            }

            tokio::select! {
                () = trigger.notify.notified() => {}
                () = time::sleep(interval) => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    })
}

/// Errors that prevent the worker thread from starting.
#[derive(Debug, Error)]
pub enum WorkerStartError {
    /// The background Tokio runtime could not be created.
    #[error("could not start the extraction runtime: {0}")]
    Runtime(#[source] io::Error),

    /// The worker thread could not be spawned.
    #[error("could not spawn the extraction thread: {0}")]
    Thread(#[source] io::Error),
}

/// A running extraction loop on its own runtime thread.
pub struct ExtractionWorker {
    trigger: WorkerTrigger,
    shutdown: Option<watch::Sender<bool>>,
    thread: Option<StdJoinHandle<()>>,
}

impl ExtractionWorker {
    /// Spawn the loop on a dedicated current-thread runtime.
    ///
    /// # Errors
    ///
    /// Returns [`WorkerStartError`] when the runtime or thread cannot be created.
    pub fn start(
        store: Arc<Store>,
        interval: Duration,
        trigger: WorkerTrigger,
    ) -> Result<Self, WorkerStartError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(WorkerStartError::Runtime)?;
        let (shutdown_sender, shutdown_receiver) = watch::channel(false);
        let thread_trigger = trigger.clone();
        let thread = std::thread::Builder::new()
            .name("lestuds-worker".to_owned())
            .spawn(move || {
                runtime.block_on(async move {
                    let loop_task =
                        run_worker_loop(store, interval, shutdown_receiver, thread_trigger);
                    let _ = loop_task.await;
                });
            })
            .map_err(WorkerStartError::Thread)?;

        Ok(Self {
            trigger,
            shutdown: Some(shutdown_sender),
            thread: Some(thread),
        })
    }

    /// The trigger shared with the API and the app.
    #[must_use]
    pub const fn trigger(&self) -> &WorkerTrigger {
        &self.trigger
    }

    /// Stop the loop and wait for its thread to finish.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(true);
        }
        self.trigger.notify();
        if let Some(thread) = self.thread.take() {
            // The join can wait for a pass already inside a fetch, bounded by the
            // fetcher's 15 s global timeout.
            let _ = thread.join();
        }
    }
}

impl Drop for ExtractionWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock_gate(gate: &ExtractionGate) -> MutexGuard<'_, ()> {
    gate.lock().unwrap_or_else(PoisonError::into_inner)
}
