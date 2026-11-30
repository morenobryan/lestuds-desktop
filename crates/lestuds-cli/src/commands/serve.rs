//! The `serve` subcommand: host the loopback API and the extraction worker.

use std::sync::Arc;

use anyhow::Context;
use lestuds_api::{
    start, ApiConfig, ApiMode, ExtractionGate, ExtractionWorker, WorkerTrigger, WORKER_INTERVAL,
};
use lestuds_store::{config, paths, Store};
use tokio::sync::{broadcast, Mutex, Notify, RwLock};

/// Arguments for `lestuds serve`.
#[derive(Debug, clap::Args)]
pub struct ServeArgs {
    /// Loopback port to bind; defaults to the configured port.
    #[arg(long)]
    pub port: Option<u16>,
}

/// Run `lestuds serve` until Ctrl-C or SIGTERM, returning the process exit code.
///
/// # Errors
///
/// Returns a startup error when config/token initialization, the store or the
/// loopback bind fails, and a signal/runtime error on shutdown.
pub fn run(args: &ServeArgs) -> anyhow::Result<std::process::ExitCode> {
    let home = paths::resolve_home().context("resolve the data directory")?;
    let (config, token) = config::init(&home).context("initialize config and token")?;
    let port = args.port.unwrap_or(config.port);

    let mut store = Store::open(&paths::database_path(&home)).context("open the database")?;
    store.migrate().context("migrate the database")?;
    let store = Arc::new(store);

    let (events, _receiver) = broadcast::channel(64);
    let extraction_gate = ExtractionGate::default();
    let extraction_trigger = Arc::new(Notify::new());
    let api = start(ApiConfig {
        home,
        store: Arc::clone(&store),
        port,
        token: Arc::new(RwLock::new(token)),
        config: Arc::new(RwLock::new(config)),
        config_lock: Arc::new(Mutex::new(())),
        events: events.clone(),
        extraction_gate: Arc::clone(&extraction_gate),
        extraction_trigger: Arc::clone(&extraction_trigger),
        mode: ApiMode::Headless,
        pairing: None,
    })
    .context("start the API")?;

    println!(
        "lestuds serve listening on http://{} (token in the data directory)",
        api.addr
    );
    println!("pairing is unavailable in serve mode; start the lestuds app to pair an extension");

    let worker = ExtractionWorker::start(
        store,
        WORKER_INTERVAL,
        WorkerTrigger::new(extraction_gate, events, extraction_trigger),
    )
    .context("start the extraction worker")?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("start the signal runtime")?;
    runtime.block_on(wait_for_shutdown())?;

    worker.shutdown();
    api.shutdown();
    Ok(std::process::ExitCode::SUCCESS)
}

async fn wait_for_shutdown() -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};

        let mut terminate = signal(SignalKind::terminate()).context("listen for SIGTERM")?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result.context("listen for SIGINT")?,
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await.context("listen for Ctrl-C")?;
    }
    Ok(())
}
