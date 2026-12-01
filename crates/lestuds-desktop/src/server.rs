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

#[cfg(test)]
use lestuds_api::WorkerStartError;
use lestuds_api::{
    start, worker_status_channel, ApiConfig, ApiHandle, ApiMode, ChangeEvent, ConfigLock,
    ExtractionGate, ExtractionWorker, PairPrompt, PairingManager, RunTrigger, StartError,
    WorkerTrigger, COMMAND_TIMEOUT, WORKER_INTERVAL,
};
use lestuds_store::{config, Store};
use tokio::sync::{broadcast, watch, Notify};

use crate::settings::SettingsService;

/// How often the forwarding thread polls the broadcast or watch receiver.
const FORWARD_POLL: Duration = Duration::from_millis(25);

/// How many forwarding ticks pass before the prompt snapshot is refreshed even
/// without a watch notification, so expired requests leave the modal promptly.
const PAIRING_REFRESH_TICKS: u32 = 4;

/// The change-event bus capacity shared by the app host.
const EVENT_CAPACITY: usize = 64;

/// Whether the app hosts a live API or is running without one.
pub enum ServerState {
    /// The loopback API is bound and serving.
    Running(Box<ApiHandle>),
    /// The API could not start; the message is safe to show in the shell.
    Unavailable(String),
}

/// The app-owned API, worker and event bus.
pub struct HostedApi {
    state: ServerState,
    store: Arc<Store>,
    worker: Option<ExtractionWorker>,
    events: broadcast::Sender<ChangeEvent>,
    gate: ExtractionGate,
    notify: Arc<Notify>,
    pairing: Option<PairingManager>,
    settings: Option<SettingsService>,
    config_lock: ConfigLock,
    worker_status: watch::Sender<Option<String>>,
    worker_error: Option<String>,
    change_inbox_error: Option<String>,
    pairing_inbox_error: Option<String>,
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
        let (worker_status, _worker_status_receiver) = worker_status_channel();
        let config_lock: ConfigLock = Arc::new(tokio::sync::Mutex::new(()));
        let mut settings = None;

        let (state, pairing) = match config::init(home) {
            Ok((config, token)) => {
                let port = config.port;
                let config = Arc::new(tokio::sync::RwLock::new(config));
                let token = Arc::new(tokio::sync::RwLock::new(token));
                settings = Some(SettingsService::new(
                    home.to_path_buf(),
                    Arc::clone(&config),
                    Arc::clone(&token),
                    Arc::clone(&config_lock),
                ));
                let pairing = PairingManager::new(
                    home.to_path_buf(),
                    Arc::clone(&config),
                    Arc::clone(&token),
                    format!("http://127.0.0.1:{port}"),
                    Arc::clone(&config_lock),
                );
                let api_config = ApiConfig {
                    home: home.to_path_buf(),
                    store: Arc::clone(&store),
                    port,
                    token,
                    config,
                    config_lock: Arc::clone(&config_lock),
                    events: events.clone(),
                    extraction_gate: Arc::clone(&gate),
                    extraction_trigger: Arc::clone(&notify),
                    mode: ApiMode::Desktop,
                    pairing: Some(pairing.clone()),
                    command_timeout: lestuds_api::COMMAND_TIMEOUT,
                    canonical_port: Some(port),
                };
                let state = match start(api_config) {
                    Ok(handle) => ServerState::Running(Box::new(handle)),
                    Err(error) => ServerState::Unavailable(unavailable_for_start_error(error)),
                };
                (state, Some(pairing))
            }
            Err(error) => (
                ServerState::Unavailable(format!("API unavailable ({error})")),
                None,
            ),
        };

        let worker = ExtractionWorker::start(
            Arc::clone(&store),
            WORKER_INTERVAL,
            WorkerTrigger::with_status(
                Arc::clone(&gate),
                events.clone(),
                Arc::clone(&notify),
                worker_status.clone(),
            ),
        );
        let mut worker_error = None;
        let worker = match worker {
            Ok(worker) => Some(worker),
            Err(error) => {
                worker_error = Some(format!("API worker unavailable ({error})"));
                None
            }
        };

        Self {
            state,
            store,
            worker,
            events,
            gate,
            notify,
            pairing,
            settings,
            config_lock,
            worker_status,
            worker_error,
            change_inbox_error: None,
            pairing_inbox_error: None,
        }
    }

    /// The current server state.
    #[must_use]
    pub const fn state(&self) -> &ServerState {
        &self.state
    }

    /// The shell banner: API availability plus worker/refresh startup failures.
    #[must_use]
    pub fn status_message(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let ServerState::Unavailable(message) = &self.state {
            parts.push(message.clone());
        }
        if let Some(error) = &self.worker_error {
            parts.push(error.clone());
        }
        let pass_error = self.worker_status.borrow().clone();
        if let Some(error) = pass_error {
            parts.push(error);
        }
        if let Some(error) = &self.change_inbox_error {
            parts.push(error.clone());
        }
        if let Some(error) = &self.pairing_inbox_error {
            parts.push(error.clone());
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }

    /// Inject a worker-start failure to test the banner composition.
    ///
    /// The real failure path is in [`HostedApi::start`]; forcing a runtime or
    /// thread-spawn failure without a test-only seam is not portable.
    #[cfg(test)]
    fn inject_worker_error_for_test(&mut self, error: &WorkerStartError) {
        self.worker_error = Some(format!("API worker unavailable ({error})"));
    }

    /// Inject a pass failure to test the shell banner composition.
    #[cfg(test)]
    fn inject_worker_pass_error_for_test(&self, message: &str) {
        let _ = self.worker_status.send_replace(Some(message.to_owned()));
    }

    /// Surface a change-inbox forwarding failure in the shell banner.
    pub fn report_change_inbox_error(&mut self, error: &io::Error) {
        self.change_inbox_error = Some(format!("live refresh unavailable ({error})"));
    }

    /// Surface a pairing-inbox forwarding failure in the shell banner.
    pub fn report_pairing_inbox_error(&mut self, error: &io::Error) {
        self.pairing_inbox_error = Some(format!("pairing unavailable ({error})"));
    }

    /// The pairing service while the app hosts it.
    #[must_use]
    pub const fn pairing(&self) -> Option<&PairingManager> {
        self.pairing.as_ref()
    }

    /// The connection and capture settings service.
    ///
    /// Available even when the API could not bind, so the port can be fixed and
    /// retried after a restart. `None` only when config initialization failed.
    #[must_use]
    pub const fn settings(&self) -> Option<&SettingsService> {
        self.settings.as_ref()
    }

    /// The shared config mutation lock used by pairing, capture defaults and settings.
    #[must_use]
    pub fn config_lock(&self) -> ConfigLock {
        Arc::clone(&self.config_lock)
    }

    /// The bound address while the API is running.
    #[must_use]
    pub const fn addr(&self) -> Option<SocketAddr> {
        match &self.state {
            ServerState::Running(handle) => Some(handle.addr),
            ServerState::Unavailable(_) => None,
        }
    }

    /// A trigger for the same configured commands the HTTP routes execute.
    ///
    /// Returns `None` while the API is unavailable, because a command could not
    /// report its proposals back to a live loopback server.
    #[must_use]
    pub fn run_trigger(&self) -> Option<RunTrigger> {
        let ServerState::Running(handle) = &self.state else {
            return None;
        };
        Some(RunTrigger::new(
            Arc::clone(&self.store),
            Arc::clone(&handle.config),
            Arc::clone(&handle.token),
            Arc::clone(&self.config_lock),
            format!("http://{}", handle.addr),
            COMMAND_TIMEOUT,
        ))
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

    /// Subscribe a [`PairingInbox`] forwarding thread to pending pairing prompts.
    ///
    /// Returns `None` when config initialization failed and no pairing service exists.
    ///
    /// # Errors
    ///
    /// Returns the thread-spawn error when forwarding cannot start.
    #[must_use]
    pub fn pairing_inbox(&self) -> Option<io::Result<PairingInbox>> {
        self.pairing
            .as_ref()
            .map(|pairing| PairingInbox::spawn(pairing.clone()))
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

/// Map a failed API start to the shell's stable copy.
///
/// Only an actual address-in-use failure is a port conflict; every other bind
/// error keeps its detail so the user is not told to free a port that is free.
fn unavailable_for_start_error(error: StartError) -> String {
    match error {
        StartError::Bind { source, .. } if source.kind() == io::ErrorKind::AddrInUse => {
            "API unavailable (port in use)".to_owned()
        }
        StartError::Bind { source, .. } => {
            format!("API unavailable (could not bind the API port: {source})")
        }
        other => format!("API unavailable ({other})"),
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

/// A debounced queue of pending pairing prompts for the app's timer.
///
/// The manager's watch generation wakes the forwarding thread immediately; a periodic
/// refresh also lets expired requests disappear without any user action. The shell's
/// timer drains the snapshot and presents one prompt at a time.
pub struct PairingInbox {
    pending: Arc<AtomicBool>,
    latest: Arc<Mutex<Vec<PairPrompt>>>,
    stop: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PairingInbox {
    /// Start forwarding `manager`'s pending prompts into a debounced queue.
    ///
    /// # Errors
    ///
    /// Returns the thread-spawn error when the forwarding thread cannot start.
    pub fn spawn(manager: PairingManager) -> io::Result<Self> {
        let pending = Arc::new(AtomicBool::new(false));
        let latest = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_pending = Arc::clone(&pending);
        let thread_latest = Arc::clone(&latest);
        let thread_stop = Arc::clone(&stop);
        let mut updates = manager.subscribe();
        let thread = thread::Builder::new()
            .name("lestuds-pairing".to_owned())
            .spawn(move || {
                let mut ticks: u32 = 0;
                let mut last: Vec<PairPrompt> = Vec::new();
                while !thread_stop.load(Ordering::Acquire) {
                    let notified = updates.has_changed().unwrap_or(false);
                    if notified {
                        let _ = updates.borrow_and_update();
                    }
                    ticks = ticks.wrapping_add(1);
                    if notified || ticks.is_multiple_of(PAIRING_REFRESH_TICKS) {
                        let current = manager.pending();
                        if current != last {
                            {
                                let mut latest =
                                    thread_latest.lock().unwrap_or_else(PoisonError::into_inner);
                                latest.clone_from(&current);
                            }
                            thread_pending.store(true, Ordering::Release);
                            last = current;
                        }
                    }
                    thread::sleep(FORWARD_POLL);
                }
            })?;

        Ok(Self {
            pending,
            latest,
            stop,
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Drain the debounced snapshot, returning it only when it changed.
    pub fn take_pending(&self) -> Option<Vec<PairPrompt>> {
        if !self.pending.swap(false, Ordering::AcqRel) {
            return None;
        }
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        Some(latest.clone())
    }
}

impl Drop for PairingInbox {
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

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io;

    use lestuds_api::{StartError, WorkerStartError};

    #[test]
    fn bind_errors_distinguish_addr_in_use_from_other_failures() {
        let in_use = StartError::Bind {
            port: 18765,
            source: io::Error::new(io::ErrorKind::AddrInUse, "already in use"),
        };
        assert_eq!(
            unavailable_for_start_error(in_use),
            "API unavailable (port in use)"
        );

        let denied = StartError::Bind {
            port: 18765,
            source: io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        };
        let message = unavailable_for_start_error(denied);
        assert!(
            message.starts_with("API unavailable (could not bind"),
            "message: {message}"
        );
        assert!(
            !message.contains("port in use"),
            "a non-AddrInUse bind failure must not be called a port conflict: {message}"
        );
    }

    #[test]
    fn worker_and_change_inbox_failures_surface_in_the_banner() {
        let home = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
        store.migrate().expect("migrate");
        let mut hosted = HostedApi::start(home.path(), Arc::new(store));

        hosted.inject_worker_error_for_test(&WorkerStartError::Thread(io::Error::other(
            "worker boom",
        )));
        hosted.report_change_inbox_error(&io::Error::other("inbox boom"));
        let message = hosted.status_message().expect("banner message");
        assert!(message.contains("worker boom"), "message: {message}");
        assert!(message.contains("inbox boom"), "message: {message}");
    }

    #[test]
    fn a_worker_pass_failure_appears_in_the_banner_until_a_clean_pass() {
        let home = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&home.path().join("lestuds.db")).expect("store");
        store.migrate().expect("migrate");
        let hosted = HostedApi::start(home.path(), Arc::new(store));

        hosted.inject_worker_pass_error_for_test("extraction pass failed: disk full");
        let message = hosted.status_message().expect("banner message");
        assert!(message.contains("disk full"), "message: {message}");

        let _ = hosted.worker_status.send_replace(None);
        assert!(
            hosted
                .status_message()
                .is_none_or(|message| !message.contains("disk full")),
            "a clean pass clears the pass error"
        );
    }
}
