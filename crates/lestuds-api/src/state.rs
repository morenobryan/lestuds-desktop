//! Shared server state, startup and the shutdown handle.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
    sync::Arc,
    thread::JoinHandle,
    time::Duration,
};

use lestuds_core::{Clock, SystemClock};
use lestuds_store::{
    config::{Config, ConfigError, Token},
    Store, StoreError,
};
use thiserror::Error;
use tokio::sync::{broadcast, oneshot, Notify, RwLock};

use crate::{
    captures::CaptureLedger,
    config_store::{rotate_token, ConfigLock},
    error::ApiError,
    events::ChangeEvent,
    pairing::PairingManager,
    worker::{ExtractionGate, WorkerTrigger},
};

/// How the API is being hosted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiMode {
    /// Hosted by the desktop app; the approval prompt is available.
    Desktop,
    /// Headless `lestuds serve`; pairing is unavailable.
    Headless,
}

/// Everything [`start`] needs to bind and serve the API.
pub struct ApiConfig {
    /// The lestuds data directory.
    pub home: PathBuf,
    /// The shared store handle used by route handlers.
    pub store: Arc<Store>,
    /// Requested loopback port; `0` asks the OS for an ephemeral port.
    pub port: u16,
    /// The live bearer token, swappable by token rotation.
    pub token: Arc<RwLock<Token>>,
    /// The live configuration, including paired origins.
    pub config: Arc<RwLock<Config>>,
    /// Serializes read-modify-write changes to the shared configuration.
    pub config_lock: ConfigLock,
    /// Change-event broadcast bus shared with the app.
    pub events: broadcast::Sender<ChangeEvent>,
    /// The process-wide extraction gate shared with the app's manual Extract.
    pub extraction_gate: ExtractionGate,
    /// The wake signal shared with the extraction loop.
    pub extraction_trigger: Arc<Notify>,
    /// Whether this process hosts the desktop approval prompt.
    pub mode: ApiMode,
    /// The in-memory pairing service; `None` in headless mode.
    pub pairing: Option<PairingManager>,
    /// Maximum wall-clock time for one configured section command.
    pub command_timeout: Duration,
    /// The configured port captured before any `--port` override.
    ///
    /// Canonicality is decided after binding: a nonzero bound port equal to this
    /// value is the canonical host and may reconcile every running run. Any
    /// other binding is a secondary host and only reconciles stale runs.
    /// Desktop passes the configured port; `serve` passes the pre-persist port.
    pub canonical_port: Option<u16>,
}

/// Whether a successful bind at `bound_port` is the canonical host.
///
/// Port `0` is never canonical because the bound port is unknown until after the
/// bind, and an ephemeral binding cannot prove ownership of the configured port.
#[must_use]
pub fn is_canonical_host(bound_port: u16, canonical_port: Option<u16>) -> bool {
    bound_port != 0 && canonical_port == Some(bound_port)
}

/// State cloned into middleware and route handlers.
#[derive(Clone)]
pub struct AppState {
    pub home: PathBuf,
    pub store: Arc<Store>,
    pub token: Arc<RwLock<Token>>,
    pub config: Arc<RwLock<Config>>,
    pub config_lock: ConfigLock,
    pub events: broadcast::Sender<ChangeEvent>,
    pub extraction_trigger: Arc<Notify>,
    pub mode: ApiMode,
    pub pairing: Option<PairingManager>,
    /// The actual loopback base URL after binding.
    pub api_url: String,
    /// Maximum wall-clock time for one configured section command.
    pub command_timeout: Duration,
    /// Captures this process created, which `captures/{id}/undo` may delete.
    pub captures: CaptureLedger,
}

impl AppState {
    /// Run `work` against the store on a blocking thread.
    ///
    /// SQLite calls can wait on a busy write lock; running them on the
    /// current-thread server runtime would stall every connection, so handlers
    /// route all store access through here.
    ///
    /// # Errors
    ///
    /// Returns a `500` when the blocking task panics or is cancelled; whatever
    /// `work` returns is passed through untouched.
    pub async fn blocking<T, F>(&self, work: F) -> Result<T, ApiError>
    where
        T: Send + 'static,
        F: FnOnce(&Store) -> T + Send + 'static,
    {
        let store = Arc::clone(&self.store);
        tokio::task::spawn_blocking(move || work(&store))
            .await
            .map_err(|_| ApiError::internal("internal", "store task failed"))
    }

    fn from_config(config: &ApiConfig, addr: SocketAddr) -> Self {
        Self {
            home: config.home.clone(),
            store: Arc::clone(&config.store),
            token: Arc::clone(&config.token),
            config: Arc::clone(&config.config),
            config_lock: Arc::clone(&config.config_lock),
            events: config.events.clone(),
            extraction_trigger: Arc::clone(&config.extraction_trigger),
            mode: config.mode,
            pairing: config.pairing.clone(),
            api_url: format!("http://{addr}"),
            command_timeout: config.command_timeout,
            captures: CaptureLedger::default(),
        }
    }
}

/// A running loopback API server.
pub struct ApiHandle {
    /// The bound loopback address, including the OS-assigned port when `0` was asked.
    pub addr: SocketAddr,
    /// The live bearer token.
    pub token: Arc<RwLock<Token>>,
    /// The live configuration.
    pub config: Arc<RwLock<Config>>,
    /// Serializes read-modify-write changes to the shared configuration.
    pub config_lock: ConfigLock,
    /// The change-event broadcast bus.
    pub events: broadcast::Sender<ChangeEvent>,
    /// The data directory holding `config.json` and the token file.
    home: PathBuf,
    /// The process-wide extraction gate shared with manual Extract.
    pub extraction_gate: ExtractionGate,
    /// The configured maximum wall-clock time for one section command.
    pub command_timeout: Duration,
    /// The in-memory pairing service; `None` in headless mode.
    pub pairing: Option<PairingManager>,
    extraction_trigger: Arc<Notify>,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl ApiHandle {
    /// Stop the server and wait for its thread to finish.
    pub fn shutdown(mut self) {
        self.stop();
    }

    /// Ask the extraction loop for an immediate pass.
    pub fn trigger_extraction(&self) {
        self.extraction_trigger.notify_one();
    }

    /// Replace the live bearer token with a fresh `0600` one.
    ///
    /// Requests already in flight may finish with the old token; the next request
    /// is checked against the new value. Paired origins are not changed.
    ///
    /// # Errors
    ///
    /// Propagates [`Token::rotate`] random or filesystem failures.
    pub async fn rotate_token(&self) -> Result<Token, ConfigError> {
        rotate_token(&self.home, &self.token, &self.config_lock).await
    }

    /// Build the loop trigger that shares this handle's gate and event bus.
    #[must_use]
    pub fn worker_trigger(&self) -> WorkerTrigger {
        WorkerTrigger::new(
            Arc::clone(&self.extraction_gate),
            self.events.clone(),
            Arc::clone(&self.extraction_trigger),
        )
    }

    fn stop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for ApiHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Extra age beyond the command timeout before a running run is considered
/// interrupted at startup.
///
/// The database assumes one active host. Age-based reconciliation must not
/// fail a fresh run that another process is still executing, so a run is only
/// reconciled after its configured timeout plus this margin.
const INTERRUPT_SAFETY_MARGIN: Duration = Duration::from_secs(180);

/// Errors that prevent the API from starting.
#[derive(Debug, Error)]
pub enum StartError {
    /// The loopback port could not be bound.
    #[error("could not bind the API to 127.0.0.1:{port}: {source}")]
    Bind {
        /// The requested port (`0` when an ephemeral port was asked for).
        port: u16,
        /// The underlying bind error.
        #[source]
        source: io::Error,
    },

    /// The bound listener could not be configured for the async runtime.
    #[error("could not prepare the API listener: {0}")]
    Listener(#[source] io::Error),

    /// The background Tokio runtime could not be created.
    #[error("could not start the API runtime: {0}")]
    Runtime(#[source] io::Error),

    /// The server thread could not be spawned.
    #[error("could not spawn the API thread: {0}")]
    Thread(#[source] io::Error),

    /// Runs left running by a previous process could not be reconciled.
    #[error("could not reconcile interrupted runs: {0}")]
    Reconcile(#[source] StoreError),
}

/// Bind `127.0.0.1` and serve the API on a background thread.
///
/// The listener is bound before this function returns, so `addr` is valid immediately
/// and a bind conflict is reported as [`StartError::Bind`] rather than asynchronously.
///
/// # Errors
///
/// Returns [`StartError::Bind`] when the loopback port is unavailable,
/// [`StartError::Listener`] when the listener cannot be configured,
/// [`StartError::Runtime`] when the background runtime cannot be built, and
/// [`StartError::Thread`] when its thread cannot be spawned.
pub fn start(config: ApiConfig) -> Result<ApiHandle, StartError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port)).map_err(|source| {
        StartError::Bind {
            port: config.port,
            source,
        }
    })?;
    listener
        .set_nonblocking(true)
        .map_err(StartError::Listener)?;
    let addr = listener.local_addr().map_err(StartError::Listener)?;

    let state = AppState::from_config(&config, addr);
    // The canonical host owns command execution on this database, so a crash
    // and quick relaunch must clear every orphaned running row. Decide after
    // binding: the same configured port reached through an explicit --port is
    // still canonical, while a genuinely different or ephemeral bind is not.
    if is_canonical_host(addr.port(), config.canonical_port) {
        state
            .store
            .fail_all_running_runs(SystemClock.now())
            .map_err(StartError::Reconcile)?;
    } else {
        let stale_after = state
            .command_timeout
            .saturating_add(INTERRUPT_SAFETY_MARGIN);
        let stale_after = time::Duration::try_from(stale_after).unwrap_or(time::Duration::MAX);
        state
            .store
            .fail_interrupted_runs(SystemClock.now(), stale_after)
            .map_err(StartError::Reconcile)?;
    }
    if let Some(pairing) = state.pairing.as_ref() {
        pairing.set_api_url(format!("http://{addr}"));
    }
    let ApiConfig {
        home,
        token,
        config,
        config_lock,
        events,
        extraction_gate,
        command_timeout,
        extraction_trigger,
        pairing,
        ..
    } = config;

    let router = crate::router(state);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(StartError::Runtime)?;
    let (shutdown_sender, shutdown_receiver) = oneshot::channel();

    let thread = std::thread::Builder::new()
        .name("lestuds-api".to_string())
        .spawn(move || {
            runtime.block_on(async move {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                    return;
                };
                let _served = axum::serve(listener, router)
                    .with_graceful_shutdown(async move {
                        let _ = shutdown_receiver.await;
                    })
                    .await;
            });
        })
        .map_err(StartError::Thread)?;

    Ok(ApiHandle {
        addr,
        token,
        config,
        config_lock,
        events,
        home,
        extraction_gate,
        command_timeout,
        pairing,
        extraction_trigger,
        shutdown: Some(shutdown_sender),
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::{broadcast, RwLock};

    #[test]
    fn handle_and_state_share_the_event_bus() {
        let directory = tempfile::tempdir().expect("tempdir");
        let home = directory.path();
        let mut store = Store::open(&home.join("lestuds.db")).expect("store");
        store.migrate().expect("migrate");
        let config = Config::load(home).expect("config");
        let token = Token::load_or_create(home).expect("token");
        let (events, _receiver) = broadcast::channel(4);
        let api = ApiConfig {
            home: home.to_path_buf(),
            store: Arc::new(store),
            port: 0,
            token: Arc::new(RwLock::new(token)),
            config: Arc::new(RwLock::new(config)),
            config_lock: Arc::new(tokio::sync::Mutex::new(())),
            events: events.clone(),
            extraction_gate: ExtractionGate::default(),
            extraction_trigger: Arc::new(Notify::new()),
            mode: ApiMode::Desktop,
            pairing: None,
            command_timeout: crate::commands::COMMAND_TIMEOUT,
            canonical_port: None,
        };

        let state = AppState::from_config(&api, SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let configured_timeout = api.command_timeout;
        let handle = start(api).expect("start");

        assert!(state.events.same_channel(&events));
        assert!(handle.events.same_channel(&state.events));
        assert_eq!(
            handle.command_timeout, configured_timeout,
            "the handle carries the configured command timeout"
        );
        handle.shutdown();
    }
}
