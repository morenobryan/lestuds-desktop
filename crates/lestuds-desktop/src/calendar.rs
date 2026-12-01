//! Calendar free/busy types and the pure prefill rule.
//!
//! Only start and end times ever cross this boundary. Nothing here knows about
//! event titles, attendees or locations, and nothing here spawns a process.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use time::OffsetDateTime;

/// How far ahead the prefill looks for the next busy block, in minutes.
pub const HORIZON_MINUTES: u32 = 120;

/// What the calendar lets this app do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarAccess {
    /// The user has not been asked yet.
    NotDetermined,
    /// The user said no.
    Denied,
    /// A policy forbids access.
    Restricted,
    /// Free/busy may be read.
    Granted,
    /// No helper, or it failed; treated like no access.
    Unavailable,
}

/// One busy block, start inclusive and end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusyInterval {
    /// When the block starts.
    pub start: OffsetDateTime,
    /// When the block ends.
    pub end: OffsetDateTime,
}

/// Why a provider call produced no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CalendarError {
    /// No helper is available on this build.
    #[error("calendar helper unavailable")]
    Unavailable,
    /// The helper did not answer in time.
    #[error("calendar helper timed out")]
    Timeout,
    /// The helper failed, or its output was not understood.
    #[error("calendar helper failed")]
    Failed,
    /// Access is not granted, so there is nothing to read.
    #[error("calendar access not granted")]
    NotGranted(CalendarAccess),
}

/// A source of calendar access and free/busy data.
///
/// Implementations may block, so callers run them on the background executor.
pub trait CalendarProvider: Send + Sync {
    /// The current access state, without prompting.
    fn access(&self) -> CalendarAccess;

    /// Ask the user for access if undecided; the only call that may prompt.
    fn request_access(&self) -> CalendarAccess;

    /// Busy blocks overlapping `from..to`.
    ///
    /// # Errors
    ///
    /// Returns a [`CalendarError`] when the answer is unavailable.
    fn busy(
        &self,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> Result<Vec<BusyInterval>, CalendarError>;
}

/// What the calendar suggests for the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefill {
    /// Set the moment to this many minutes; `None` means 60+.
    Minutes(Option<u32>),
    /// The user is in a busy block now; leave the moment alone.
    Busy,
    /// Under five free minutes; leave the moment alone.
    TooShort,
}

/// Map the time until the next busy block to a bench option.
///
/// Busy intervals are clipped to the horizon and merged; malformed ones
/// (`end <= start`) are ignored.
#[must_use]
pub fn prefill_minutes(now: OffsetDateTime, busy: &[BusyInterval]) -> Prefill {
    let horizon_end = now + time::Duration::minutes(i64::from(HORIZON_MINUTES));
    let mut next_start: Option<OffsetDateTime> = None;
    for interval in busy {
        if interval.end <= interval.start || interval.end <= now || interval.start >= horizon_end {
            continue;
        }
        if interval.start <= now {
            return Prefill::Busy;
        }
        next_start = Some(next_start.map_or(interval.start, |best| best.min(interval.start)));
    }
    let Some(start) = next_start else {
        return Prefill::Minutes(None);
    };
    match (start - now).whole_minutes() {
        60.. => Prefill::Minutes(None),
        30..=59 => Prefill::Minutes(Some(30)),
        15..=29 => Prefill::Minutes(Some(15)),
        5..=14 => Prefill::Minutes(Some(5)),
        _ => Prefill::TooShort,
    }
}

/// File name of the helper binary.
pub const HELPER_NAME: &str = "lestuds-calendar-helper";

/// Environment variable that overrides helper discovery (tests and smoke runs).
pub const HELPER_ENV: &str = "LESTUDS_CALENDAR_HELPER";

/// The path `build.rs` baked in, when `swiftc` built the helper.
pub const BAKED_HELPER: Option<&str> = option_env!("LESTUDS_CALENDAR_HELPER_BUILT");

/// Largest helper output accepted, in bytes.
pub const MAX_HELPER_OUTPUT: usize = 64 * 1024;

/// How long `status` and `busy` may take before the helper is killed.
pub const HELPER_TIMEOUT: Duration = Duration::from_secs(2);

/// How long `request` may take: the user may be answering a system prompt.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(45);

/// How often a running helper is polled.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Pick the helper to run.
///
/// Order: the env override, a sibling of the executable, then the path baked in
/// at build time. The override wins even if the file is missing, so
/// tests can point at a script; the others must exist.
#[must_use]
pub fn resolve_helper(
    env: Option<OsString>,
    exe_dir: Option<&Path>,
    baked: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = env.filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    exe_dir
        .map(|dir| dir.join(HELPER_NAME))
        .filter(|path| path.is_file())
        .or_else(|| baked.map(Path::to_path_buf).filter(|path| path.is_file()))
}

/// A [`CalendarProvider`] that runs the Swift helper as a child process.
#[derive(Debug, Clone)]
pub struct HelperCalendar {
    path: Option<PathBuf>,
    timeout: Duration,
    request_timeout: Duration,
}

impl HelperCalendar {
    /// A provider for `path` (`None` means unavailable) with `timeout` for the
    /// non-prompting calls.
    #[must_use]
    pub const fn new(path: Option<PathBuf>, timeout: Duration) -> Self {
        Self {
            path,
            timeout,
            request_timeout: REQUEST_TIMEOUT,
        }
    }

    /// Override how long `request` may wait for the user.
    #[must_use]
    pub const fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Find the helper from the environment, the executable's directory and the
    /// build-time path.
    #[must_use]
    pub fn discover() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf));
        let path = resolve_helper(
            std::env::var_os(HELPER_ENV),
            exe_dir.as_deref(),
            BAKED_HELPER.map(Path::new),
        );
        Self::new(path, HELPER_TIMEOUT)
    }

    fn run(&self, args: &[String], timeout: Duration) -> Result<Vec<u8>, CalendarError> {
        let path = self.path.as_ref().ok_or(CalendarError::Unavailable)?;
        let mut child = Command::new(path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| CalendarError::Unavailable)?;
        let Some(mut stdout) = child.stdout.take() else {
            stop(&mut child);
            return Err(CalendarError::Failed);
        };
        let (sender, receiver) = mpsc::channel();
        let reader = thread::Builder::new()
            .name("calendar-helper-reader".to_owned())
            .spawn(move || {
                let mut output = Vec::new();
                let limit = u64::try_from(MAX_HELPER_OUTPUT + 1).unwrap_or(u64::MAX);
                let result = stdout.by_ref().take(limit).read_to_end(&mut output);
                let _ = sender.send(result.map(|_| output));
            });
        if reader.is_err() {
            stop(&mut child);
            return Err(CalendarError::Failed);
        }
        wait_for_output(&mut child, &receiver, timeout)
    }

    fn run_access(&self, command: &str, timeout: Duration) -> CalendarAccess {
        self.run(&[command.to_owned()], timeout)
            .ok()
            .and_then(|bytes| parse_access(&bytes))
            .unwrap_or(CalendarAccess::Unavailable)
    }
}

/// Kill a child and reap it so it never lingers as a zombie.
fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Wait for `child` to exit and hand back its bounded stdout.
///
/// The child is killed and reaped on timeout, on oversized output and on any
/// error. The reader thread is never joined: a grandchild that inherited the pipe
/// could keep it open, and the answer must not wait on that.
fn wait_for_output(
    child: &mut Child,
    receiver: &Receiver<std::io::Result<Vec<u8>>>,
    timeout: Duration,
) -> Result<Vec<u8>, CalendarError> {
    let deadline = Instant::now() + timeout;
    let mut output: Option<Vec<u8>> = None;
    loop {
        if output.is_none() {
            match receiver.try_recv() {
                Ok(Ok(bytes)) => {
                    if bytes.len() > MAX_HELPER_OUTPUT {
                        stop(child);
                        return Err(CalendarError::Failed);
                    }
                    output = Some(bytes);
                }
                Ok(Err(_)) => {
                    stop(child);
                    return Err(CalendarError::Failed);
                }
                Err(_) => {}
            }
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return Err(CalendarError::Failed);
                }
                if let Some(bytes) = output {
                    return Ok(bytes);
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                return match receiver.recv_timeout(remaining) {
                    Ok(Ok(bytes)) if bytes.len() <= MAX_HELPER_OUTPUT => Ok(bytes),
                    Ok(_) | Err(RecvTimeoutError::Disconnected) => Err(CalendarError::Failed),
                    Err(RecvTimeoutError::Timeout) => Err(CalendarError::Timeout),
                };
            }
            Ok(None) => {}
            Err(_) => {
                stop(child);
                return Err(CalendarError::Failed);
            }
        }
        if Instant::now() >= deadline {
            stop(child);
            return Err(CalendarError::Timeout);
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn access_from_name(name: &str) -> Option<CalendarAccess> {
    match name {
        "not_determined" => Some(CalendarAccess::NotDetermined),
        "denied" => Some(CalendarAccess::Denied),
        "restricted" => Some(CalendarAccess::Restricted),
        "granted" => Some(CalendarAccess::Granted),
        _ => None,
    }
}

fn parse_access(bytes: &[u8]) -> Option<CalendarAccess> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    access_from_name(value.get("access")?.as_str()?)
}

fn parse_busy(bytes: &[u8]) -> Result<Vec<BusyInterval>, CalendarError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| CalendarError::Failed)?;
    let Some(blocks) = value.get("busy").and_then(Value::as_array) else {
        return Err(parse_access(bytes).map_or(CalendarError::Failed, CalendarError::NotGranted));
    };
    blocks
        .iter()
        .map(|block| {
            let time = |key: &str| {
                block
                    .get(key)
                    .and_then(Value::as_i64)
                    .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
            };
            match (time("start"), time("end")) {
                (Some(start), Some(end)) => Ok(BusyInterval { start, end }),
                _ => Err(CalendarError::Failed),
            }
        })
        .collect()
}

impl CalendarProvider for HelperCalendar {
    fn access(&self) -> CalendarAccess {
        self.run_access("status", self.timeout)
    }

    fn request_access(&self) -> CalendarAccess {
        self.run_access("request", self.request_timeout)
    }

    fn busy(
        &self,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> Result<Vec<BusyInterval>, CalendarError> {
        let args = [
            "busy".to_owned(),
            from.unix_timestamp().to_string(),
            to.unix_timestamp().to_string(),
        ];
        parse_busy(&self.run(&args, self.timeout)?)
    }
}
