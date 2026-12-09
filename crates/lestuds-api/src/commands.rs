//! Execution of configured section commands.
//!
//! A trigger creates a running run, then a background task spawns the configured
//! argv directly (never through a shell), hands it only the documented
//! `LESTUDS_*` environment and waits up to the configured timeout while retaining
//! a bounded tail of stdout and stderr. Completion records the terminal status,
//! the log excerpt and the number of suggestions or verdicts the command posted.
//!
//! The executor owns finishing. If a client (or another path) already finished
//! the run while the process was unwinding, the terminal row is left untouched.
//! A timeout kills the directly spawned child; descendants it started are not
//! guaranteed to be terminated, but the run still reaches `failed`.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use lestuds_core::{Clock, SectionId, SectionKind, SystemClock};
use lestuds_store::{
    config::{Config, Token},
    Run, RunKind, RunStatus, Store, StoreError,
};
use thiserror::Error;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::RwLock,
};

use crate::{config_store::ConfigLock, error::ApiError, state::AppState};

/// Default maximum wall-clock time for one configured command.
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

/// The environment handed to a configured command.
///
/// It contains only the documented values; the child never inherits the API
/// process's environment or secrets.
#[derive(Clone)]
pub struct CommandEnvironment {
    /// The live loopback API base URL.
    pub api_url: String,
    /// The live bearer token.
    pub token: String,
    /// The section the run belongs to.
    pub section: String,
    /// `evergreen` or `fast-moving`.
    pub section_kind: &'static str,
}

/// The result of one command execution after the run row has been updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutcome {
    /// The final run status.
    pub status: RunStatus,
    /// The bounded output tail, when the command produced any.
    pub log_excerpt: Option<String>,
    /// Suggestions or verdicts recorded for the run.
    pub proposal_count: u32,
}

/// A failure to resolve or start a configured section command.
#[derive(Debug, Error)]
pub enum RunTriggerError {
    /// The section does not exist or has been archived.
    #[error("section does not exist")]
    SectionNotFound,
    /// The section has no command configured for the requested kind.
    #[error("no command is configured for this section")]
    NoCommand,
    /// The configured executable path is not usable.
    #[error("invalid command: {0}")]
    InvalidCommand(String),
    /// This section/kind pair already has a running command.
    #[error("a run of this kind is already running")]
    AlreadyRunning,
    /// The run row could not be created or read.
    #[error(transparent)]
    Store(StoreError),
    /// The execution task could not be started.
    #[error("could not start the run: {0}")]
    Thread(String),
}

impl From<StoreError> for RunTriggerError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::InvalidSection => Self::SectionNotFound,
            StoreError::RunAlreadyRunning => Self::AlreadyRunning,
            other => Self::Store(other),
        }
    }
}

impl From<RunTriggerError> for ApiError {
    fn from(error: RunTriggerError) -> Self {
        match error {
            RunTriggerError::SectionNotFound => {
                Self::not_found("section_not_found", "section does not exist")
            }
            RunTriggerError::NoCommand => {
                Self::conflict("no_command", "no command is configured for this section")
            }
            RunTriggerError::InvalidCommand(detail) => Self::conflict("invalid_command", detail),
            RunTriggerError::AlreadyRunning => {
                Self::conflict("already_running", "a run of this kind is already running")
            }
            RunTriggerError::Store(error) => Self::from_store(error),
            RunTriggerError::Thread(message) => Self::internal("run_start_failed", message),
        }
    }
}

/// Resolve the configured command and start a run for `section`.
///
/// The command configuration and live token are read under the shared config
/// lock so a concurrent settings save cannot mix an old command with a new
/// token. A missing command is rejected before a run row exists.
///
/// # Errors
///
/// Returns `404 section_not_found` for an unknown or archived section,
/// `409 no_command` when the section has no command for `kind`,
/// `409 invalid_command` for a relative executable path, and
/// `409 already_running` when this section/kind pair is already running.
pub async fn trigger(
    state: &AppState,
    kind: RunKind,
    section_id: SectionId,
) -> Result<Run, ApiError> {
    let (run, argv, environment) = prepare_run(
        &state.store,
        &state.config,
        &state.config_lock,
        &state.token,
        &state.api_url,
        kind,
        section_id,
    )
    .await?;

    let store = Arc::clone(&state.store);
    let timeout = state.command_timeout;
    let started = run.clone();
    tokio::spawn(async move {
        let _ = run_command(store, started, &argv, &environment, timeout).await;
    });

    Ok(run)
}

/// Resolve a command, create its running row and build the child environment.
///
/// The caller owns execution. The shared HTTP route spawns [`run_command`] on
/// the API runtime; [`RunTrigger`] runs the same sequence on its own execution
/// thread for the desktop shell.
async fn prepare_run(
    store: &Arc<Store>,
    config: &Arc<RwLock<Config>>,
    config_lock: &ConfigLock,
    token: &Arc<RwLock<Token>>,
    api_url: &str,
    kind: RunKind,
    section_id: SectionId,
) -> Result<(Run, Vec<String>, CommandEnvironment), RunTriggerError> {
    let section = {
        let store = Arc::clone(store);
        blocking_store(move || store.get_section(section_id))
            .await?
            .ok_or(RunTriggerError::SectionNotFound)?
    };

    let (argv, token) = {
        let _guard = config_lock.lock().await;
        let config = config.read().await;
        let argv = config
            .section_commands
            .get(&section_id.to_string())
            .and_then(|spec| spec.argv(kind))
            .map(<[String]>::to_vec)
            .ok_or(RunTriggerError::NoCommand)?;
        lestuds_store::config::validate_executable_path(&argv)
            .map_err(|error| RunTriggerError::InvalidCommand(error.to_string()))?;
        drop(config);
        let token = token.read().await.expose().to_string();
        (argv, token)
    };

    let run = {
        let store = Arc::clone(store);
        blocking_store(move || store.create_run_unless_running(kind, section_id, SystemClock.now()))
            .await?
    };
    let environment = CommandEnvironment {
        api_url: api_url.to_owned(),
        token,
        section: section.name,
        section_kind: section_kind_name(section.kind),
    };
    Ok((run, argv, environment))
}

/// Run a store call on a blocking thread so a busy SQLite lock cannot stall the
/// runtime that hosts the API.
async fn blocking_store<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, StoreError> + Send + 'static,
) -> Result<T, RunTriggerError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result.map_err(RunTriggerError::from),
        Err(error) => Err(RunTriggerError::Thread(error.to_string())),
    }
}

/// A cloneable handle that starts configured section commands off the UI thread.
///
/// The API route uses the same [`prepare_run`] and [`run_command`] functions, so
/// the desktop Refresh/Audit buttons cannot diverge from
/// `POST /api/v1/sections/{id}/refresh|audit`. Each trigger runs on its own
/// named thread with a current-thread Tokio runtime, which keeps the GPUI
/// background executor free of a runtime dependency.
#[derive(Clone)]
pub struct RunTrigger {
    store: Arc<Store>,
    config: Arc<RwLock<Config>>,
    token: Arc<RwLock<Token>>,
    config_lock: ConfigLock,
    api_url: String,
    command_timeout: Duration,
}

impl RunTrigger {
    /// Build a trigger over the live API state components.
    #[must_use]
    pub const fn new(
        store: Arc<Store>,
        config: Arc<RwLock<Config>>,
        token: Arc<RwLock<Token>>,
        config_lock: ConfigLock,
        api_url: String,
        command_timeout: Duration,
    ) -> Self {
        Self {
            store,
            config,
            token,
            config_lock,
            api_url,
            command_timeout,
        }
    }

    /// The timeout this trigger applies to each command.
    #[must_use]
    pub const fn command_timeout(&self) -> Duration {
        self.command_timeout
    }

    /// Redact the live token from a log before it is rendered.
    ///
    /// New command logs are already redacted before storage; this is the
    /// defense-in-depth pass for rows written by older processes or arbitrary
    /// finish requests.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        self.token.try_read().map_or_else(
            |_| text.to_owned(),
            |token| redact_secret(text, token.expose()),
        )
    }

    /// Resolve the configured command, create a running run and return it.
    ///
    /// Execution continues on the trigger's own thread after this returns, so
    /// the caller observes `running` first and completion through the store.
    ///
    /// # Errors
    ///
    /// Returns [`RunTriggerError`] when the section, command or run is invalid,
    /// or when the execution thread cannot be started.
    pub fn trigger(&self, kind: RunKind, section_id: SectionId) -> Result<Run, RunTriggerError> {
        let trigger = self.clone();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("lestuds-run".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = sender.send(Err(RunTriggerError::Thread(error.to_string())));
                        return;
                    }
                };
                runtime.block_on(async move {
                    match prepare_run(
                        &trigger.store,
                        &trigger.config,
                        &trigger.config_lock,
                        &trigger.token,
                        &trigger.api_url,
                        kind,
                        section_id,
                    )
                    .await
                    {
                        Ok((run, argv, environment)) => {
                            let _ = sender.send(Ok(run.clone()));
                            let _ = run_command(
                                trigger.store,
                                run,
                                &argv,
                                &environment,
                                trigger.command_timeout,
                            )
                            .await;
                        }
                        Err(error) => {
                            let _ = sender.send(Err(error));
                        }
                    }
                });
            })
            .map_err(|error| RunTriggerError::Thread(error.to_string()))?;

        receiver.recv().unwrap_or_else(|_| {
            Err(RunTriggerError::Thread(
                "the run thread stopped before creating a run".to_owned(),
            ))
        })
    }
}

/// Execute `argv` for `run`, then record the terminal row.
///
/// A spawn failure, nonzero exit or timeout marks the run failed with an
/// explanatory tail. Success finishes it. When the run is already terminal, the
/// existing row wins; nothing is overwritten.
pub async fn run_command(
    store: Arc<Store>,
    run: Run,
    argv: &[String],
    environment: &CommandEnvironment,
    timeout: Duration,
) -> CommandOutcome {
    let Some((program, arguments)) = argv.split_first() else {
        return complete(
            &store,
            &run,
            RunStatus::Failed,
            Some("no command was supplied".to_string()),
        );
    };

    let program = match resolve_program(program) {
        Ok(program) => program,
        Err(message) => {
            return complete(&store, &run, RunStatus::Failed, Some(message));
        }
    };

    let mut command = Command::new(program);
    command
        .args(arguments)
        .env_clear()
        .env("LESTUDS_API_URL", &environment.api_url)
        .env("LESTUDS_TOKEN", &environment.token)
        .env("LESTUDS_RUN_ID", run.id.to_string())
        .env("LESTUDS_SECTION", &environment.section)
        .env("LESTUDS_SECTION_KIND", environment.section_kind)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return complete(
                &store,
                &run,
                RunStatus::Failed,
                Some(format!("failed to start command: {error}")),
            );
        }
    };

    let stdout = child
        .stdout
        .take()
        .map(|pipe| tokio::spawn(read_tail(pipe, lestuds_store::LOG_EXCERPT_LIMIT)));
    let stderr = child
        .stderr
        .take()
        .map(|pipe| tokio::spawn(read_tail(pipe, lestuds_store::LOG_EXCERPT_LIMIT)));

    let (status, mut note) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(exit)) if exit.success() => (RunStatus::Finished, None),
        Ok(Ok(exit)) => (
            RunStatus::Failed,
            Some(format!("command exited with {exit}")),
        ),
        Ok(Err(error)) => (
            RunStatus::Failed,
            Some(format!("could not wait for the command: {error}")),
        ),
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            (
                RunStatus::Failed,
                Some(format!("command timed out after {timeout:?}")),
            )
        }
    };

    let mut log = String::new();
    append_tail(&mut log, stdout).await;
    append_tail(&mut log, stderr).await;
    if let Some(note) = note.take() {
        if !log.is_empty() && !log.ends_with('\n') {
            log.push('\n');
        }
        log.push_str(&note);
    }
    let log = redact_secret(&log, &environment.token);
    let log = bounded_log(&log);
    let excerpt = (!log.is_empty()).then_some(log);

    complete(&store, &run, status, excerpt)
}

/// Replace the live bearer token wherever it appears in command output.
///
/// Commands receive the token so they can post their proposals back, and a
/// command that prints its environment would otherwise persist the secret in
/// the run log. Redaction happens before the bounded tail is stored.
#[must_use]
pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_owned();
    }
    text.replace(secret, "[redacted]")
}

/// Resolve a bare executable name through the API process's `PATH`.
///
/// Absolute paths pass through unchanged. A relative path containing a
/// separator is rejected because it names a file relative to the API's working
/// directory rather than a `PATH` entry. The child environment remains limited
/// to the documented `LESTUDS_*` values; only resolution uses the parent `PATH`.
fn resolve_program(program: &str) -> Result<PathBuf, String> {
    let search = std::env::var_os("PATH");
    resolve_program_in(program, search.as_deref())
}

/// Resolve against an explicit `PATH`, skipping empty or relative components.
fn resolve_program_in(program: &str, search: Option<&OsStr>) -> Result<PathBuf, String> {
    let path = Path::new(program);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    if program.chars().any(std::path::is_separator) {
        return Err(format!(
            "command {program:?} contains a path separator but is not absolute"
        ));
    }
    let Some(search) = search else {
        return Err(format!(
            "command {program:?} cannot be resolved because PATH is not set"
        ));
    };
    for directory in std::env::split_paths(search) {
        if !directory.is_absolute() {
            continue;
        }
        let candidate = directory.join(program);
        if candidate.is_absolute() && is_executable(&candidate) {
            return Ok(candidate);
        }
    }
    Err(format!("command {program:?} was not found on PATH"))
}

/// Whether `path` is a file the current user can execute.
fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Read a pipe to EOF while retaining only its last `limit` bytes.
async fn read_tail(mut pipe: impl AsyncRead + Unpin, limit: usize) -> Vec<u8> {
    let mut tail = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if let Some(bytes) = chunk.get(..read) {
                    tail.extend_from_slice(bytes);
                }
                if tail.len() > limit {
                    let excess = tail.len() - limit;
                    tail.drain(..excess);
                }
            }
        }
    }
    tail
}

/// Append one pipe's tail as UTF-8 text.
///
/// A descendant that outlives the command can keep a pipe open after the child
/// exits; wait only briefly so the run still reaches a terminal row.
async fn append_tail(log: &mut String, task: Option<tokio::task::JoinHandle<Vec<u8>>>) {
    let Some(mut task) = task else {
        return;
    };
    let bytes = match tokio::time::timeout(Duration::from_secs(1), &mut task).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => return,
        Err(_) => {
            task.abort();
            return;
        }
    };
    if bytes.is_empty() {
        return;
    }
    if !log.is_empty() && !log.ends_with('\n') {
        log.push('\n');
    }
    log.push_str(&String::from_utf8_lossy(&bytes));
}

/// Update the run row to its terminal state and report what is stored.
fn complete(
    store: &Store,
    run: &Run,
    status: RunStatus,
    log_excerpt: Option<String>,
) -> CommandOutcome {
    match store.finish_run_recording_proposals(
        run.id,
        status,
        log_excerpt.as_deref(),
        SystemClock.now(),
    ) {
        Ok(finished) => outcome(finished),
        Err(StoreError::RunNotRunning) => store.get_run(run.id).ok().flatten().map_or_else(
            || fallback_outcome(store, run, status, log_excerpt),
            outcome,
        ),
        Err(_) => fallback_outcome(store, run, status, log_excerpt),
    }
}

/// Report the store's counted proposals even when the terminal update fails.
fn fallback_outcome(
    store: &Store,
    run: &Run,
    status: RunStatus,
    log_excerpt: Option<String>,
) -> CommandOutcome {
    CommandOutcome {
        status,
        log_excerpt,
        proposal_count: store.count_run_proposals(run.id).unwrap_or(0),
    }
}

fn outcome(run: Run) -> CommandOutcome {
    CommandOutcome {
        status: run.status,
        log_excerpt: run.log_excerpt,
        proposal_count: run.proposal_count,
    }
}

/// Retain the last [`lestuds_store::LOG_EXCERPT_LIMIT`] bytes on a character boundary.
fn bounded_log(log: &str) -> String {
    let limit = lestuds_store::LOG_EXCERPT_LIMIT;
    if log.len() <= limit {
        return log.to_string();
    }
    let mut start = log.len() - limit;
    while start < log.len() && !log.is_char_boundary(start) {
        start += 1;
    }
    log.get(start..).map_or_else(String::new, str::to_string)
}

/// The environment spelling of a section kind.
const fn section_kind_name(kind: lestuds_core::SectionKind) -> &'static str {
    match kind {
        SectionKind::Evergreen => "evergreen",
        SectionKind::FastMoving => "fast-moving",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lestuds_core::{SectionKind, SystemClock, UuidGen};
    use lestuds_store::{RunKind, Store};

    fn test_store() -> (tempfile::TempDir, Store) {
        let directory = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&directory.path().join("commands.db")).expect("store");
        store.migrate().expect("migrate");
        (directory, store)
    }

    #[cfg(unix)]
    #[test]
    fn resolve_program_skips_relative_path_components() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().expect("tempdir");
        let tool = directory.path().join("lestuds-test-tool");
        std::fs::write(&tool, b"#!/bin/sh\n").expect("write tool");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))
            .expect("make executable");

        let search = std::env::join_paths([Path::new("relative"), Path::new(""), directory.path()])
            .expect("join path");
        let resolved = resolve_program_in("lestuds-test-tool", Some(search.as_os_str()))
            .expect("resolve absolute component");
        assert_eq!(resolved, tool);
        assert!(resolved.is_absolute());

        let relative_only =
            std::env::join_paths([Path::new("relative"), Path::new("")]).expect("join path");
        assert!(resolve_program_in("lestuds-test-tool", Some(relative_only.as_os_str())).is_err());
        assert!(resolve_program_in("lestuds-test-tool", Some(OsStr::new(""))).is_err());
    }

    #[test]
    fn fallback_outcome_surfaces_counted_proposals() {
        let (_directory, store) = test_store();
        let section = store
            .insert_section_with_kind("Reading", SectionKind::Evergreen, &UuidGen)
            .expect("section");
        let run = store
            .create_run(RunKind::Refresh, section.id, SystemClock.now())
            .expect("run");
        store
            .insert_suggestions(
                run.id,
                &[lestuds_store::NewSuggestion {
                    section_id: section.id,
                    url: "https://example.com/fallback".to_string(),
                    title: "Fallback".to_string(),
                    medium: lestuds_core::Medium::Article,
                    est_minutes: None,
                    rationale: "counted".to_string(),
                    source: None,
                }],
                SystemClock.now(),
            )
            .expect("suggestion");

        let outcome = fallback_outcome(
            &store,
            &run,
            RunStatus::Failed,
            Some("store error".to_string()),
        );
        assert_eq!(outcome.status, RunStatus::Failed);
        assert_eq!(outcome.log_excerpt.as_deref(), Some("store error"));
        assert_eq!(outcome.proposal_count, 1);
    }

    #[tokio::test]
    async fn run_command_leaves_an_already_terminal_run_untouched() {
        let (_directory, store) = test_store();
        let store = Arc::new(store);
        let section = store
            .insert_section_with_kind("Reading", SectionKind::Evergreen, &UuidGen)
            .expect("section");
        let run = store
            .create_run(RunKind::Refresh, section.id, SystemClock.now())
            .expect("run");
        let terminal = store
            .finish_run(
                run.id,
                RunStatus::Finished,
                Some("client-finished"),
                0,
                SystemClock.now(),
            )
            .expect("finish");

        let environment = CommandEnvironment {
            api_url: "http://127.0.0.1:1".to_string(),
            token: "not-used".to_string(),
            section: section.name,
            section_kind: "evergreen",
        };
        let outcome = run_command(
            Arc::clone(&store),
            terminal.clone(),
            &["/bin/echo".to_string(), "late".to_string()],
            &environment,
            Duration::from_secs(5),
        )
        .await;

        assert_eq!(outcome.status, RunStatus::Finished);
        assert_eq!(outcome.log_excerpt.as_deref(), Some("client-finished"));
        assert_eq!(outcome.proposal_count, 0);
        assert_eq!(
            store.get_run(run.id).expect("get run"),
            Some(terminal),
            "the terminal row must not be overwritten"
        );
    }
}
