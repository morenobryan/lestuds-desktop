//! Hosting the loopback API and extraction worker from the native app.
//!
//! The app opens the store first and hands the same [`Arc<Store>`] to this
//! module, so HTTP requests, the worker loop and the study loop all see one
//! database. A bind conflict leaves the study loop untouched: the server state
//! becomes [`ServerState::Unavailable`] and the shell shows the message.
//!
//! [`ChangeInbox`] is the GPUI-free bridge from the API's broadcast bus to the
//! shell's timer. A std thread forwards events into one debounced flag, and the
//! app's timer drains it and schedules a refresh only when something changed.

use std::{
    io,
    net::SocketAddr,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use lestuds_api::{
    start, ApiConfig, ApiHandle, ApiMode, ChangeEvent, ExtractionGate, ExtractionWorker,
    StartError, WorkerTrigger, WORKER_INTERVAL,
};
use lestuds_store::{config, Store};
use tokio::sync::{broadcast, Notify};

/// How often the forwarding thread polls the broadcast receiver.
const FORWARD_POLL: Duration = Duration::from_millis(25);

/// The change-event bus capacity shared by the app host.
const EVENT_CAPACITY: usize = 64;

/// Whether the app hosts a live API or is running without one.
pub enum ServerState {
    /// The loopback API is bound and serving.
    Running(ApiHandle),
    /// The API could not start; the message is safe to show in the shell.
    Unavailable(String),
}

/// The app-owned API, worker and event bus.
pub struct HostedApi {
    state: ServerState,
    worker: Option<ExtractionWorker>,
    events: broadcast::Sender<ChangeEvent>,
    gate: ExtractionGate,
    notify: Arc<Notify>,
}

impl HostedApi {
    /// Start the API in desktop mode and the extraction loop over `store`.
    ///
    /// Config and token are initialized atomically. A bind conflict is recorded
    /// as [`ServerState::Unavailable`] with the port-in-use message; the caller's
    /// study loop keeps working. The worker still starts so local captures can be
    /// extracted, but external captures are impossible while the API is down.
    #[must_use]
    pub fn start(home: &Path, store: Arc<Store>) -> Self {
        let (events, _receiver) = broadcast::channel(EVENT_CAPACITY);
        let gate = ExtractionGate::default();
        let notify = Arc::new(Notify::new());

        let state = match config::init(home) {
            Ok((config, token)) => {
                let api_config = ApiConfig {
                    home: home.to_path_buf(),
                    store: Arc::clone(&store),
                    port: config.port,
                    token: Arc::new(tokio::sync::RwLock::new(token)),
                    config: Arc::new(tokio::sync::RwLock::new(config)),
                    events: events.clone(),
                    extraction_gate: Arc::clone(&gate),
                    extraction_trigger: Arc::clone(&notify),
                    mode: ApiMode::Desktop,
                };
                match start(api_config) {
                    Ok(handle) => ServerState::Running(handle),
                    Err(StartError::Bind { .. }) => {
                        ServerState::Unavailable("API unavailable (port in use)".to_owned())
                    }
                    Err(error) => ServerState::Unavailable(format!("API unavailable ({error})")),
                }
            }
            Err(error) => ServerState::Unavailable(format!("API unavailable ({error})")),
        };

        let worker = ExtractionWorker::start(
            store,
            WORKER_INTERVAL,
            WorkerTrigger::new(Arc::clone(&gate), events.clone(), Arc::clone(&notify)),
        )
        .ok();

        Self {
            state,
            worker,
            events,
            gate,
            notify,
        }
    }

    /// The current server state.
    #[must_use]
    pub const fn state(&self) -> &ServerState {
        &self.state
    }

    /// The shell message for an unavailable API, or `None` while running.
    #[must_use]
    pub fn status_message(&self) -> Option<String> {
        match &self.state {
            ServerState::Running(_) => None,
            ServerState::Unavailable(message) => Some(message.clone()),
        }
    }

    /// The bound address while the API is running.
    #[must_use]
    pub const fn addr(&self) -> Option<SocketAddr> {
        match &self.state {
            ServerState::Running(handle) => Some(handle.addr),
            ServerState::Unavailable(_) => None,
        }
    }

    /// The process-wide gate shared with the app's manual Extract.
    #[must_use]
    pub fn extraction_gate(&self) -> ExtractionGate {
        Arc::clone(&self.gate)
    }

    /// Ask the extraction loop for an immediate pass.
    pub fn trigger_extraction(&self) {
        self.notify.notify_one();
    }

    /// Subscribe a [`ChangeInbox`] forwarding thread to this host's events.
    ///
    /// # Errors
    ///
    /// Returns the thread-spawn error when forwarding cannot start.
    pub fn change_inbox(&self) -> io::Result<ChangeInbox> {
        ChangeInbox::spawn(self.events.subscribe())
    }

    /// Stop the worker and the API server.
    pub fn shutdown(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.shutdown();
        }
        if let ServerState::Running(handle) = std::mem::replace(
            &mut self.state,
            ServerState::Unavailable("stopped".to_owned()),
        ) {
            handle.shutdown();
        }
    }
}

impl Drop for HostedApi {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// A debounced queue of change events for the app's timer.
///
/// A std thread polls the broadcast receiver and sets one flag. The shell's
/// timer calls [`ChangeInbox::take_pending`]; many events inside one interval
/// therefore produce at most one refresh, and silence produces none.
pub struct ChangeInbox {
    pending: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl ChangeInbox {
    /// Start forwarding `receiver` into a debounced queue.
    ///
    /// # Errors
    ///
    /// Returns the thread-spawn error when the forwarding thread cannot start.
    pub fn spawn(mut receiver: broadcast::Receiver<ChangeEvent>) -> io::Result<Self> {
        let pending = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_pending = Arc::clone(&pending);
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("lestuds-changes".to_owned())
            .spawn(move || {
                while !thread_stop.load(Ordering::Acquire) {
                    match receiver.try_recv() {
                        Ok(_) => thread_pending.store(true, Ordering::Release),
                        Err(broadcast::error::TryRecvError::Lagged(_)) => {
                            thread_pending.store(true, Ordering::Release);
                        }
                        Err(broadcast::error::TryRecvError::Empty) => {
                            thread::sleep(FORWARD_POLL);
                        }
                        Err(broadcast::error::TryRecvError::Closed) => break,
                    }
                }
            })?;

        Ok(Self {
            pending,
            stop,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Whether an event arrived since the last drain.
    #[must_use]
    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    /// Drain the debounced flag, returning whether a refresh is due.
    pub fn take_pending(&self) -> bool {
        self.pending.swap(false, Ordering::AcqRel)
    }
}

impl Drop for ChangeInbox {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }
}
