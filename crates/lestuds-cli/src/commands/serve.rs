//! The `serve` subcommand: host the loopback API and the extraction worker.

use std::sync::Arc;

use anyhow::Context;
use lestuds_api::{
    start, worker_status_channel, ApiConfig, ApiMode, ExtractionGate, ExtractionWorker,
    WorkerTrigger, WORKER_INTERVAL,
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

/// The requested bind port and the pre-override configured port.
///
/// The API decides canonicality after binding by comparing the bound port with
/// `canonical_port`, so `--port <configured>` still counts as canonical.
fn serve_binding(args: &ServeArgs, configured_port: u16) -> (u16, Option<u16>) {
    let port = args.port.unwrap_or(configured_port);
    // An ephemeral bind is never canonical. Decide it here so `--port 0` does
    // not depend on which ephemeral port the OS happens to assign.
    let canonical_port = (port != 0).then_some(configured_port);
    (port, canonical_port)
}

/// Run `lestuds serve` until Ctrl-C or SIGTERM, returning the process exit code.
///
/// # Errors
///
/// Returns a startup error when config/token initialization, the store or the
/// loopback bind fails, and a signal/runtime error on shutdown.
#[allow(clippy::too_many_lines)]
pub fn run(args: &ServeArgs) -> anyhow::Result<std::process::ExitCode> {
    let home = paths::resolve_home().context("resolve the data directory")?;
    let (config, token) = config::init(&home).context("initialize config and token")?;
    let (port, canonical_port) = serve_binding(args, config.port);
    let mut persisted = config.clone();

    // Persist a concrete `--port` before the listener answers, so a CLI probe that
    // races the startup cannot read the old port from `config.json`. Port `0`
    // (ephemeral) is persisted after binding, when its real value is known.
    if let Some(requested) = args.port.filter(|port| *port != 0) {
        if persisted.port != requested {
            let previous = persisted.port;
            let mut next = persisted.clone();
            next.port = requested;
            match next.save(&home) {
                Ok(()) => {
                    persisted = next;
                    println!(
                        "note: --port {requested} was persisted as the configured port; CLI \
                         commands now use it"
                    );
                }
                Err(error) => eprintln!(
                    "warning: could not persist --port {requested} ({error}); CLI commands may \
                     keep using port {previous}"
                ),
            }
        }
    }

    let mut store = Store::open(&paths::database_path(&home)).context("open the database")?;
    store.migrate().context("migrate the database")?;
    let store = Arc::new(store);

    let (events, _receiver) = broadcast::channel(64);
    let extraction_gate = ExtractionGate::default();
    let extraction_trigger = Arc::new(Notify::new());
    let (worker_status, _worker_status_receiver) = worker_status_channel();
    let api = start(ApiConfig {
        home: home.clone(),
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
        command_timeout: lestuds_api::COMMAND_TIMEOUT,
        canonical_port,
    })
    .context("start the API")?;

    // An ephemeral `--port 0` becomes a real port only after binding; persist it so
    // later CLI commands reach this listener.
    if args.port == Some(0) {
        let effective = api.addr.port();
        if persisted.port != effective {
            let previous = persisted.port;
            persisted.port = effective;
            match persisted.save(&home) {
                Ok(()) => println!(
                    "note: --port 0 bound {effective} and persisted it as the configured port; \
                     CLI commands now use it"
                ),
                Err(error) => eprintln!(
                    "warning: could not persist the bound port {effective} ({error}); CLI \
                     commands may keep using port {previous}"
                ),
            }
        }
    }

    println!(
        "lestuds serve listening on http://{} (token in the data directory)",
        api.addr
    );

    println!("pairing is unavailable in serve mode; start the lestuds app to pair an extension");

    let worker = ExtractionWorker::start(
        store,
        WORKER_INTERVAL,
        WorkerTrigger::with_status(extraction_gate, events, extraction_trigger, worker_status),
    )
    .context("start the extraction worker")?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("start the signal runtime")?;
    runtime.block_on(async {
        let mut status = worker.subscribe_status();
        // A pass can fail before this subscription is created; print the current
        // failure first, then print only later changes.
        let initial = status.borrow_and_update().clone();
        if let Some(message) = initial {
            eprintln!("{message}");
        }
        let shutdown = wait_for_shutdown();
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                result = &mut shutdown => {
                    result?;
                    break;
                }
                changed = status.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    let message = status.borrow_and_update().clone();
                    if let Some(message) = message {
                        eprintln!("{message}");
                    }
                }
            }
        }
        Ok::<(), anyhow::Error>(())
    })?;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(port: Option<u16>) -> ServeArgs {
        ServeArgs { port }
    }

    #[test]
    fn serve_without_an_override_is_canonical() {
        let (port, canonical) = serve_binding(&args(None), 8765);
        assert_eq!(port, 8765);
        assert_eq!(canonical, Some(8765));
        assert!(lestuds_api::is_canonical_host(port, canonical));
    }

    #[test]
    fn serve_with_the_configured_port_override_is_still_canonical() {
        let (port, canonical) = serve_binding(&args(Some(8765)), 8765);
        assert_eq!(port, 8765);
        assert_eq!(canonical, Some(8765));
        assert!(lestuds_api::is_canonical_host(port, canonical));
    }

    #[test]
    fn serve_with_a_different_or_ephemeral_override_is_secondary() {
        let (port, canonical) = serve_binding(&args(Some(9123)), 8765);
        assert_eq!(port, 9123);
        assert_eq!(canonical, Some(8765));
        assert!(!lestuds_api::is_canonical_host(port, canonical));

        let (port, canonical) = serve_binding(&args(Some(0)), 8765);
        assert_eq!(port, 0);
        assert_eq!(canonical, None);
        assert!(
            !lestuds_api::is_canonical_host(49_152, canonical),
            "an ephemeral bind is never canonical"
        );
    }

    #[test]
    fn port_zero_with_an_ephemeral_configured_port_is_still_secondary() {
        // A hand-edited config can already name an ephemeral-range port; --port 0
        // must still classify secondary without depending on the assigned port.
        let (port, canonical) = serve_binding(&args(Some(0)), 49_152);
        assert_eq!(port, 0);
        assert_eq!(canonical, None);
        assert!(!lestuds_api::is_canonical_host(49_152, canonical));
        assert!(!lestuds_api::is_canonical_host(60_000, canonical));
    }

    #[test]
    fn a_configured_zero_port_without_an_override_is_secondary() {
        let (port, canonical) = serve_binding(&args(None), 0);
        assert_eq!(port, 0);
        assert_eq!(canonical, None);
        assert!(!lestuds_api::is_canonical_host(49_152, canonical));
    }
}
