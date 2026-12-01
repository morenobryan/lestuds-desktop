//! Calendar free/busy types and the pure prefill rule.
//!
//! Only start and end times ever cross this boundary. Nothing here knows about
//! event titles, attendees or locations, and nothing here spawns a process.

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
