//! GPUI-free service flows that the native views run on a background executor.
//!
//! Each function performs the database or network work for one user action and
//! returns the snapshots the controller applies on the UI thread. Keeping the
//! flows here makes the native path directly testable without a window.

use std::sync::PoisonError;

use lestuds_api::ExtractionGate;
use lestuds_core::{ItemId, ItemState, Medium, Moment, Section, SectionId, SystemClock, UrlError};
use lestuds_extract::{extract, run_worker, Fetcher, HttpFetcher, Limits, WorkerReport};
use lestuds_store::{
    Content, DeletedItem, ExtractionWrite, FiledItem, InsertOutcome, MoveDirection, MoveOutcome,
};
use time::OffsetDateTime;

use crate::calendar::{
    prefill_minutes, CalendarAccess, CalendarError, CalendarOutcome, CalendarProvider,
    HORIZON_MINUTES,
};
use crate::controller::{ProgressWrite, Refresh};
use crate::review::ReviewDecision;
use crate::service::{
    DesktopError, DesktopService, DetailSnapshot, NewEntry, ReaderSnapshot, SearchRow,
};
use crate::settings::SettingsService;

/// Ask for calendar access, then compute a prefill if it was granted.
///
/// This is the only flow that may show the system permission prompt, so the
/// shell runs it only after an explicit opt-in, and always off the UI thread.
#[must_use]
pub fn calendar_opt_in(provider: &dyn CalendarProvider, now: OffsetDateTime) -> CalendarOutcome {
    let access = provider.request_access();
    calendar_outcome(provider, access, now)
}

/// Check calendar access without prompting, then compute a prefill if granted.
///
/// Every failure collapses into an outcome with no prefill; nothing here
/// returns an error, logs, or keeps anything but start/end times in memory.
#[must_use]
pub fn calendar_prefill(provider: &dyn CalendarProvider, now: OffsetDateTime) -> CalendarOutcome {
    let access = provider.access();
    calendar_outcome(provider, access, now)
}

fn calendar_outcome(
    provider: &dyn CalendarProvider,
    access: CalendarAccess,
    now: OffsetDateTime,
) -> CalendarOutcome {
    if access != CalendarAccess::Granted {
        return CalendarOutcome {
            access,
            prefill: None,
        };
    }
    let horizon = now + time::Duration::minutes(i64::from(HORIZON_MINUTES));
    match provider.busy(now, horizon) {
        Ok(busy) => CalendarOutcome {
            access,
            prefill: Some(prefill_minutes(now, &busy)),
        },
        Err(CalendarError::NotGranted(access)) => CalendarOutcome {
            access,
            prefill: None,
        },
        Err(_) => CalendarOutcome {
            access,
            prefill: None,
        },
    }
}

/// Read the bench, inbox and sections used by a session.
///
/// # Errors
///
/// Returns an error if any collection cannot be read.
pub fn collect(
    service: &DesktopService,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    let inbox = service.inbox()?;
    let mut inbox_extraction = std::collections::HashMap::new();
    for item in &inbox {
        inbox_extraction.insert(item.id, service.extraction_view(item.id)?);
    }
    Ok(Refresh {
        bench: service.bench(moment, now)?,
        inbox,
        library: service.library()?,
        sections: service.sections()?,
        lane_counts: service.lane_counts()?,
        inbox_extraction,
        reviews: service.reviews()?,
    })
}

/// Apply a prepared review decision, then read the refreshed collections.
///
/// The store owns the decision rules; this flow only sequences the write and
/// the display reads so the native shell can run both off the render thread.
///
/// # Errors
///
/// Returns the store error that rejected the decision, or a read error.
pub fn review_decision(
    service: &DesktopService,
    decision: ReviewDecision,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    service.review_decision(decision, now)?;
    collect(service, moment, now)
}

/// Capture a URL, then read the refreshed collections.
///
/// # Errors
///
/// Returns a capture or read error.
pub fn capture(
    service: &DesktopService,
    url: &str,
    medium: Medium,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(InsertOutcome, Refresh), DesktopError> {
    let outcome = capture_url(service, url, medium, now)?;
    let refresh = collect(service, moment, now)?;
    Ok((outcome, refresh))
}

/// Create an item from the Add sheet, then read the refreshed collections.
///
/// # Errors
///
/// Returns a save or read error.
pub fn create_entry(
    service: &DesktopService,
    entry: NewEntry,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(InsertOutcome, Refresh), DesktopError> {
    let outcome = service
        .create_entry(entry, now)
        .map_err(|error| friendly_capture_error(error, ""))?;
    let refresh = collect(service, moment, now)?;
    Ok((outcome, refresh))
}

/// The address to use for `input`: as typed, or with `https://` for a bare host such as
/// `example.com/post`. `None` when it is not a web address.
#[must_use]
pub fn normalized_link(input: &str) -> Option<String> {
    let input = input.trim();
    let retry = match lestuds_core::canonicalize(input) {
        Ok(_) => return Some(input.to_owned()),
        Err(UrlError::Unparsable(ref detail)) if looks_like_bare_host(input, detail) => true,
        Err(UrlError::UnsupportedScheme(ref scheme)) => {
            scheme.contains('.')
                && is_host_and_port(input, scheme)
                && !input.contains(char::is_whitespace)
                && !input.contains('@')
        }
        Err(_) => false,
    };
    let prefixed = format!("https://{input}");
    (retry && lestuds_core::canonicalize(&prefixed).is_ok()).then_some(prefixed)
}

/// What reading a link for the Add sheet found.
#[derive(Debug, Clone)]
pub struct Preview {
    /// The normalised link that was read.
    pub link: String,
    /// The saved item with this link, when there is one.
    pub existing: Option<String>,
    /// The page, or why it could not be read.
    pub page: Result<PreviewPage, String>,
}

/// A page read for the Add sheet, not yet saved.
#[derive(Debug, Clone)]
pub struct PreviewPage {
    /// The page title; empty when the page has none.
    pub title: String,
    /// `og:description` or the meta description.
    pub description: Option<String>,
    /// The reading estimate.
    pub est_minutes: u32,
    /// The extraction, stored with the item when it is saved as an article or paper.
    pub write: ExtractionWrite,
}

/// Fetch and extract `link` without saving anything, with the worker's fetch limits.
#[must_use]
pub fn preview_link(service: &DesktopService, link: &str, fetcher: &dyn Fetcher) -> Preview {
    let existing = service
        .saved_item_for(link)
        .ok()
        .flatten()
        .map(|(_, title)| title);
    let page = fetcher
        .fetch(link, &Limits::default())
        .map_err(|error| error.to_string())
        .and_then(|fetched| {
            extract(&fetched.body, &fetched.content_type, &fetched.final_url)
                .map_err(|error| error.to_string())
        })
        .map(|extracted| PreviewPage {
            title: extracted.title.clone(),
            description: extracted.description.clone(),
            est_minutes: extracted.est_minutes,
            write: ExtractionWrite {
                source_url: link.to_owned(),
                content: Content {
                    html: extracted.html,
                    text: extracted.text,
                    word_count: extracted.word_count,
                },
                title: extracted.title,
                byline: extracted.byline,
                site: extracted.site,
                est_minutes: extracted.est_minutes,
            },
        });
    Preview {
        link: link.to_owned(),
        existing,
        page,
    }
}

/// Preview with the real network fetcher.
#[must_use]
pub fn preview_link_live(service: &DesktopService, link: &str) -> Preview {
    preview_link(service, link, &HttpFetcher)
}

/// Capture `input` as typed; only a bare host such as `example.com/post`, which
/// the URL parser rejects for lacking a scheme, is retried as an https address.
fn capture_url(
    service: &DesktopService,
    input: &str,
    medium: Medium,
    now: OffsetDateTime,
) -> Result<InsertOutcome, DesktopError> {
    let first = service.capture_as(input, medium, now);
    let result = match first {
        Err(DesktopError::Url(UrlError::Unparsable(ref detail)))
            if looks_like_bare_host(input, detail) =>
        {
            service.capture_as(&format!("https://{}", input.trim()), medium, now)
        }
        // `example.com:8080/x` parses as the scheme `example.com`: a dotted
        // "scheme" followed by a port is a host, so it is retried the same way.
        Err(DesktopError::Url(UrlError::UnsupportedScheme(ref scheme)))
            if scheme.contains('.')
                && is_host_and_port(input, scheme)
                && !input.contains(char::is_whitespace)
                && !input.contains('@') =>
        {
            service.capture_as(&format!("https://{}", input.trim()), medium, now)
        }
        other => other,
    };
    result.map_err(|error| friendly_capture_error(error, input))
}

/// Whether a parse failure is a scheme-less host, such as `example.com/post`.
///
/// Anything with whitespace or an `@` (an email address), or that already starts
/// with a `scheme:` prefix, is not a web address and is never rewritten.
fn looks_like_bare_host(input: &str, detail: &str) -> bool {
    let trimmed = input.trim();
    detail.contains("relative URL without a base")
        && trimmed.contains('.')
        && !trimmed.contains(char::is_whitespace)
        && !trimmed.contains('@')
        && !has_scheme_prefix(trimmed)
}

/// Whether `input` starts with `scheme:`.
fn has_scheme_prefix(input: &str) -> bool {
    let mut chars = input.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        match c {
            ':' => return true,
            c if c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.') => {}
            _ => return false,
        }
    }
    false
}

/// Whether `input` reads `scheme:` followed by digits, i.e. a host and port the
/// parser took for a scheme. The parser lowercases schemes, so compare likewise.
fn is_host_and_port(input: &str, scheme: &str) -> bool {
    let trimmed = input.trim();
    trimmed
        .get(..scheme.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
        && trimmed[scheme.len()..]
            .strip_prefix(':')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// Replace raw URL parse errors with a plain sentence; keep other kinds.
///
/// `localhost:3000` parses as the scheme `localhost`, so a scheme followed by
/// digits is a host and port rather than a protocol.
fn friendly_capture_error(error: DesktopError, input: &str) -> DesktopError {
    match error {
        DesktopError::Url(UrlError::Unparsable(_) | UrlError::MissingHost) => {
            DesktopError::NotAWebAddress
        }
        DesktopError::Url(UrlError::UnsupportedScheme(ref scheme))
            if is_host_and_port(input, scheme) =>
        {
            DesktopError::NotAWebAddress
        }
        other => other,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod capture_input_tests {
    use super::*;

    /// A fresh throwaway store, so the table runs the real capture path.
    fn capture_result(input: &str) -> Result<InsertOutcome, DesktopError> {
        let home = tempfile::tempdir().expect("home");
        let service = DesktopService::open(home.path()).expect("service");
        capture_url(&service, input, Medium::Article, OffsetDateTime::UNIX_EPOCH)
    }

    fn error_text(input: &str) -> String {
        capture_result(input).expect_err("rejected").to_string()
    }

    const FRIENDLY: &str = "That doesn't look like a web address. Paste a full link, like https://example.com/article.";

    #[test]
    fn bare_hosts_are_retried_as_https() {
        assert!(capture_result("example.com/post").is_ok());
        assert!(capture_result(" example.com ").is_ok());
    }

    #[test]
    fn non_web_addresses_are_not_rewritten() {
        assert_eq!(error_text("bob@example.com"), FRIENDLY);
        assert_eq!(error_text("mailto:x@y.z"), "unsupported scheme: mailto");
        assert_eq!(error_text("ftp://example.com/x"), "unsupported scheme: ftp");
        assert_eq!(error_text("not a url"), FRIENDLY);
        assert_eq!(error_text("localhost"), FRIENDLY);
    }

    #[test]
    fn host_and_port_gets_the_friendly_sentence() {
        assert_eq!(error_text("localhost:3000"), FRIENDLY);
        assert_eq!(error_text("LOCALHOST:3000"), FRIENDLY);
    }

    #[test]
    fn dotted_host_with_a_port_is_retried_as_https() {
        assert!(capture_result("example.com:8080/x").is_ok());
        assert!(capture_result("Example.com:8080").is_ok());
        assert!(capture_result("www.example.com:443").is_ok());
    }

    #[test]
    fn malformed_schemes_behave_as_before() {
        // The URL parser accepts these as web addresses without any retry.
        assert!(capture_result("https:/example.com").is_ok());
        assert!(capture_result("http:example.com").is_ok());
    }

    #[test]
    fn scheme_prefix_detection() {
        assert!(has_scheme_prefix("mailto:x"));
        assert!(has_scheme_prefix("localhost:3000"));
        assert!(!has_scheme_prefix("example.com/a:b"));
        assert!(!has_scheme_prefix("1abc:x"));
    }
}

/// Run one bounded extraction pass with the real fetcher and clock.
///
/// # Errors
///
/// Returns a worker or storage error if the pass cannot run.
pub fn extract_worker(
    service: &DesktopService,
    max_jobs: usize,
) -> Result<WorkerReport, DesktopError> {
    Ok(run_worker(
        service.store().as_ref(),
        &HttpFetcher,
        &SystemClock,
        max_jobs,
    )?)
}

/// Run one extraction pass while holding the process-wide guard.
///
/// The server loop and every manual Extract action share this gate, so two
/// passes can never overlap inside one process.
///
/// # Errors
///
/// Returns a worker or storage error if the pass cannot run.
pub fn extract_worker_gated(
    service: &DesktopService,
    max_jobs: usize,
    gate: &ExtractionGate,
) -> Result<WorkerReport, DesktopError> {
    let _guard = gate.lock().unwrap_or_else(PoisonError::into_inner);
    extract_worker(service, max_jobs)
}

/// Run extraction and always attempt a refreshed read.
///
/// A fetch or storage failure still returns the refreshed collections so the UI
/// can show the item's failed/pending extraction state.
pub fn extract_and_refresh(
    service: &DesktopService,
    moment: &Moment,
    now: OffsetDateTime,
    max_jobs: usize,
) -> (
    Result<WorkerReport, DesktopError>,
    Result<Refresh, DesktopError>,
) {
    let report = service
        .rearm_failed_extractions(now)
        .and_then(|_| extract_worker(service, max_jobs));
    let refresh = collect(service, moment, now);
    (report, refresh)
}

/// Run extraction and a refreshed read while holding the shared gate.
///
/// This is the manual **Extract** path in the native shell. Re-arming failed
/// jobs happens inside the same gate, so the server loop cannot start a second
/// pass between the re-arm and the claim.
pub fn extract_and_refresh_gated(
    service: &DesktopService,
    moment: &Moment,
    now: OffsetDateTime,
    max_jobs: usize,
    gate: &ExtractionGate,
) -> (
    Result<WorkerReport, DesktopError>,
    Result<Refresh, DesktopError>,
) {
    let report = {
        let _guard = gate.lock().unwrap_or_else(PoisonError::into_inner);
        service
            .rearm_failed_extractions(now)
            .and_then(|_| extract_worker(service, max_jobs))
    };
    let refresh = collect(service, moment, now);
    (report, refresh)
}

/// Triage an inbox item, then read the refreshed collections.
///
/// # Errors
///
/// Returns a triage or read error.
pub fn triage(
    service: &DesktopService,
    id: ItemId,
    section: &str,
    estimate: Option<u32>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Section, Refresh), DesktopError> {
    let section = service.triage(id, section, estimate, now)?;
    Ok((section, collect(service, moment, now)?))
}

/// Like [`triage`], also returning the undo that sends the item back to the inbox.
///
/// # Errors
///
/// Returns a triage or read error.
pub fn triage_undoable(
    service: &DesktopService,
    id: ItemId,
    section: &str,
    estimate: Option<u32>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Section, Refresh, UndoAction), DesktopError> {
    let (filed, section) = service.triage_filed(id, section, estimate, now)?;
    let undo = UndoAction::File {
        lane: section.name.clone(),
        filed: vec![filed],
    };
    Ok((section, collect(service, moment, now)?, undo))
}

/// File a batch of inbox items, then read the refreshed collections.
///
/// The returned lane is recorded as the last-used default by awaiting
/// [`SettingsService::remember_default_section`]. This is the shipped path: it
/// must never call the blocking helper from a background/async task.
///
/// # Errors
///
/// Returns a triage or read error.
pub async fn triage_many(
    service: &DesktopService,
    ids: &[ItemId],
    section: &str,
    estimate: Option<u32>,
    settings: Option<&SettingsService>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(usize, Section, Refresh), DesktopError> {
    let (filed, section, refresh) =
        triage_many_filed(service, ids, section, estimate, settings, moment, now).await?;
    Ok((filed.len(), section, refresh))
}

/// Like [`triage_many`], also returning what filing changed on each item.
///
/// # Errors
///
/// Returns a triage or read error.
pub async fn triage_many_filed(
    service: &DesktopService,
    ids: &[ItemId],
    section: &str,
    estimate: Option<u32>,
    settings: Option<&SettingsService>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Vec<FiledItem>, Section, Refresh), DesktopError> {
    let (filed, section) = service.triage_many_filed(ids, section, estimate, now)?;
    if let Some(settings) = settings {
        let _ = settings.remember_default_section(section.id).await;
    }
    Ok((filed, section, collect(service, moment, now)?))
}

/// Synchronous batch triage for the controller's test path.
///
/// The native shell uses the async [`triage_many`] instead, so no background
/// task ever blocks on the tokio config lock.
///
/// # Errors
///
/// Returns a triage or read error.
pub fn triage_many_blocking(
    service: &DesktopService,
    ids: &[ItemId],
    section: &str,
    estimate: Option<u32>,
    settings: Option<&SettingsService>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(usize, Section, Refresh), DesktopError> {
    let (count, section) = service.triage_many(ids, section, estimate, now)?;
    if let Some(settings) = settings {
        let _ = settings.remember_default_section_blocking(section.id);
    }
    Ok((count, section, collect(service, moment, now)?))
}

/// Set or clear the single focus section, then read the refreshed collections.
///
/// # Errors
///
/// Returns a focus or read error.
pub fn set_focus(
    service: &DesktopService,
    section: Option<SectionId>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    service.set_focus(section)?;
    collect(service, moment, now)
}

/// One lane edit from Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneWrite {
    /// Create a lane with this name.
    Create(String),
    /// Rename a lane.
    Rename(SectionId, String),
    /// Choose a lane's colour, or `None` for automatic.
    Colour(SectionId, Option<u8>),
    /// Move a lane one place.
    Move(SectionId, MoveDirection),
    /// Remove (archive) a lane.
    Remove(SectionId),
}

/// What a [`LaneWrite`] did, for the confirmation line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneOutcome {
    /// The lane was created.
    Created,
    /// The lane was renamed.
    Renamed,
    /// The colour was stored.
    Recoloured,
    /// The lane moved, or `false` when it was already at that end.
    Moved(bool),
    /// The lane was removed and this many items went back to the Inbox.
    Removed(usize),
}

/// Apply one lane edit, then read the refreshed collections.
///
/// # Errors
///
/// Returns the store error that rejected the edit, or a read error.
pub fn lane_write(
    service: &DesktopService,
    write: LaneWrite,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(LaneOutcome, Refresh), DesktopError> {
    let outcome = match write {
        LaneWrite::Create(name) => service.create_lane(&name).map(|_| LaneOutcome::Created)?,
        LaneWrite::Rename(id, name) => service
            .rename_lane(id, &name)
            .map(|_| LaneOutcome::Renamed)?,
        LaneWrite::Colour(id, colour) => service
            .set_lane_colour(id, colour)
            .map(|()| LaneOutcome::Recoloured)?,
        LaneWrite::Move(id, direction) => {
            service.move_lane(id, direction).map(LaneOutcome::Moved)?
        }
        LaneWrite::Remove(id) => service
            .remove_lane(id, now)
            .map(|archived| LaneOutcome::Removed(archived.moved.len()))?,
    };
    Ok((outcome, collect(service, moment, now)?))
}

/// Move one queued item and read the refreshed collections.
///
/// # Errors
///
/// Returns a reorder or read error.
pub fn move_item(
    service: &DesktopService,
    id: ItemId,
    direction: MoveDirection,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(MoveOutcome, Refresh), DesktopError> {
    let outcome = service.move_item(id, direction)?;
    Ok((outcome, collect(service, moment, now)?))
}

/// One right-click change to an item's lane or kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retag {
    /// Move to this lane.
    Lane(SectionId),
    /// Become this kind.
    Medium(Medium),
}

/// Apply one lane or kind change, then read the refreshed collections.
///
/// The bool says whether anything changed.
///
/// # Errors
///
/// Returns the store error that rejected the change, or a read error.
pub fn retag_item(
    service: &DesktopService,
    id: ItemId,
    change: Retag,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(bool, Refresh), DesktopError> {
    let changed = match change {
        Retag::Lane(section) => service.refile_item(id, section, now)?,
        Retag::Medium(medium) => service.set_medium(id, medium, now)?,
    };
    Ok((changed, collect(service, moment, now)?))
}

/// Run one palette search off the render thread.
///
/// # Errors
///
/// Returns a search or read error.
pub fn search(
    service: &DesktopService,
    query: &str,
    limit: u32,
) -> Result<Vec<SearchRow>, DesktopError> {
    service.search(query, limit)
}

/// Open an article and read the refreshed collections.
///
/// # Errors
///
/// Returns an open or read error.
pub fn open(
    service: &DesktopService,
    id: ItemId,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(ReaderSnapshot, Refresh), DesktopError> {
    let snapshot = service.open_article(id, now)?;
    let refresh = collect(service, moment, now)?;
    Ok((snapshot, refresh))
}

/// Bring a done or archived item back to the inbox and read the refreshed collections.
///
/// # Errors
///
/// Returns a write or read error.
pub fn bring_back(
    service: &DesktopService,
    id: ItemId,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    service.bring_back_to_inbox(id, now)?;
    collect(service, moment, now)
}

/// Load one non-article item and read the refreshed collections.
///
/// # Errors
///
/// Returns a detail or read error.
pub fn detail(
    service: &DesktopService,
    id: ItemId,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    let snapshot = service.detail(id)?;
    Ok((snapshot, collect(service, moment, now)?))
}

/// Save one detail field and return the refreshed item and collections.
///
/// # Errors
///
/// Returns the store write or read error.
pub fn detail_set_position_hint(
    service: &DesktopService,
    id: ItemId,
    hint: Option<&str>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    service.set_position_hint(id, hint, now)?;
    detail(service, id, moment, now)
}

/// Save a book's page and total and return the refreshed item and collections.
///
/// # Errors
///
/// Returns the store write or read error.
pub fn detail_set_pages(
    service: &DesktopService,
    id: ItemId,
    page: u32,
    total_pages: u32,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    service.set_pages(id, page, total_pages, now)?;
    detail(service, id, moment, now)
}

/// Save a course's progress and return the refreshed item and collections.
///
/// # Errors
///
/// Returns the store write or read error.
pub fn detail_set_progress(
    service: &DesktopService,
    id: ItemId,
    percent: u8,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    service.set_course_progress(id, percent, now)?;
    detail(service, id, moment, now)
}

/// Save project notes and return the refreshed item and collections.
///
/// # Errors
///
/// Returns the store write or read error.
pub fn detail_set_notes(
    service: &DesktopService,
    id: ItemId,
    notes: Option<&str>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    service.set_detail_notes(id, notes, now)?;
    detail(service, id, moment, now)
}

/// Save the estimate from the detail screen and return the refreshed item and collections.
///
/// # Errors
///
/// Returns the store write or read error.
pub fn detail_set_estimate(
    service: &DesktopService,
    id: ItemId,
    minutes: Option<u32>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    service.set_estimate(id, minutes, now)?;
    detail(service, id, moment, now)
}

/// Set or clear one row's estimate, then read the refreshed collections.
///
/// The bool says whether anything changed.
///
/// # Errors
///
/// Returns the store error that rejected the change, or a read error.
pub fn set_estimate(
    service: &DesktopService,
    id: ItemId,
    minutes: Option<u32>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(bool, Refresh), DesktopError> {
    let changed = service.set_estimate(id, minutes, now)?;
    Ok((changed, collect(service, moment, now)?))
}

/// Mark a video or paper watched/read and return the refreshed item.
///
/// # Errors
///
/// Returns the progress or read error.
pub fn detail_mark_consumed(
    service: &DesktopService,
    id: ItemId,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(DetailSnapshot, Refresh), DesktopError> {
    service.mark_consumed(id, now)?;
    detail(service, id, moment, now)
}

/// Save an optional final progress write and mark an item complete.
///
/// # Errors
///
/// Returns a progress, completion or read error.
pub fn complete(
    service: &DesktopService,
    id: ItemId,
    write: Option<ProgressWrite>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    save_progress(service, write)?;
    service.complete(id, now)?;
    collect(service, moment, now)
}

/// Save an optional final progress write and snooze an item until `until`.
///
/// # Errors
///
/// Returns a progress, snooze or read error.
pub fn snooze(
    service: &DesktopService,
    id: ItemId,
    until: OffsetDateTime,
    write: Option<ProgressWrite>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    save_progress(service, write)?;
    service.snooze(id, until, now)?;
    collect(service, moment, now)
}

/// What an undo restores, captured before the action wrote.
#[derive(Debug, Clone, PartialEq)]
pub enum UndoAction {
    /// Return filed inbox items to the inbox.
    File {
        /// The lane they were filed into, for the confirmation copy.
        lane: String,
        /// What filing changed on each item.
        filed: Vec<FiledItem>,
    },
    /// Put a completed item back as it was.
    Complete {
        /// The item.
        id: ItemId,
        /// Whether it was being read when completed.
        was_reading: bool,
        /// The `finished_at` the completion wrote; the undo applies only while it holds.
        finished_at: OffsetDateTime,
    },
    /// Put a deleted item back, exactly as it was.
    Delete {
        /// Everything the delete removed. Boxed: it carries the item's full content.
        snapshot: Box<DeletedItem>,
    },
    /// Cancel a snooze.
    Snooze {
        /// The item.
        id: ItemId,
        /// Its `snoozed_until` before the snooze.
        previous: Option<OffsetDateTime>,
        /// The value the snooze wrote; the undo applies only while it still holds.
        until: OffsetDateTime,
    },
}

/// Like [`complete`], also returning the item as it was just before the write.
///
/// # Errors
///
/// Returns a progress, completion or read error.
pub fn complete_undoable(
    service: &DesktopService,
    id: ItemId,
    write: Option<ProgressWrite>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Refresh, Option<UndoAction>), DesktopError> {
    save_progress(service, write)?;
    let prior = service.complete_returning_state(id, now)?;
    let undo = Some(UndoAction::Complete {
        id,
        was_reading: prior == ItemState::Reading,
        finished_at: now,
    });
    Ok((collect(service, moment, now)?, undo))
}

/// Like [`snooze`], also returning the undo that cancels it.
///
/// # Errors
///
/// Returns a progress, snooze or read error.
pub fn snooze_undoable(
    service: &DesktopService,
    id: ItemId,
    until: OffsetDateTime,
    write: Option<ProgressWrite>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Refresh, Option<UndoAction>), DesktopError> {
    save_progress(service, write)?;
    let previous = service.snooze_returning_previous(id, until, now)?;
    let undo = Some(UndoAction::Snooze {
        id,
        previous,
        until,
    });
    Ok((collect(service, moment, now)?, undo))
}

/// Delete an item for good, returning the refreshed collections and the undo that
/// restores it.
///
/// # Errors
///
/// Returns [`DesktopError::ItemNotFound`] if the item is already gone, or a store or
/// read error.
pub fn delete_undoable(
    service: &DesktopService,
    id: ItemId,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Refresh, Option<UndoAction>), DesktopError> {
    let snapshot = service.delete_item_snapshot(id)?;
    let undo = Some(UndoAction::Delete {
        snapshot: Box::new(snapshot),
    });
    Ok((collect(service, moment, now)?, undo))
}

/// Revert the most recent undoable action, then read the refreshed collections.
///
/// Also returns how many items came back (one for Done and Snooze), so a batch
/// undo that only partly applied is not reported as complete.
///
/// # Errors
///
/// Returns the store's error when the item changed since, or a read error.
pub fn undo(
    service: &DesktopService,
    action: &UndoAction,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<(Refresh, usize), DesktopError> {
    let restored = match action {
        UndoAction::File { filed, .. } => service.undo_triage(filed, now)?,
        UndoAction::Complete {
            id,
            was_reading,
            finished_at,
        } => {
            service.undo_complete(*id, *was_reading, *finished_at, now)?;
            1
        }
        UndoAction::Snooze {
            id,
            previous,
            until,
        } => {
            service.undo_snooze(*id, *previous, *until, now)?;
            1
        }
        UndoAction::Delete { snapshot } => {
            service.restore_item(snapshot)?;
            1
        }
    };
    Ok((collect(service, moment, now)?, restored))
}

/// Retry one inbox item's extraction now, run a pass and re-read the collections.
///
/// The retry and the pass share the extraction gate, so the server loop cannot
/// slip a second pass between them.
pub fn retry_extraction_and_refresh_gated(
    service: &DesktopService,
    id: ItemId,
    moment: &Moment,
    now: OffsetDateTime,
    max_jobs: usize,
    gate: &ExtractionGate,
) -> (
    Result<WorkerReport, DesktopError>,
    Result<Refresh, DesktopError>,
) {
    let report = {
        let _guard = gate.lock().unwrap_or_else(PoisonError::into_inner);
        service
            .store()
            .retry_extraction(id, now)
            .map_err(DesktopError::from)
            .and_then(|_| extract_worker(service, max_jobs))
    };
    let refresh = collect(service, moment, now);
    (report, refresh)
}

/// Persist one prepared progress write, if present.
///
/// # Errors
///
/// Returns the same errors as [`DesktopService::save_progress`].
pub fn save_progress(
    service: &DesktopService,
    write: Option<ProgressWrite>,
) -> Result<(), DesktopError> {
    if let Some(write) = write {
        if write.sequence
            < write
                .committed_sequence
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        let guard = write
            .lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if write.sequence
            < write
                .committed_sequence
                .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(());
        }
        service.save_progress(write.id, write.fraction, write.at)?;
        drop(guard);
    }
    Ok(())
}

/// Persist an optional final progress write after the reader closes, then read
/// the refreshed collections.
///
/// # Errors
///
/// Returns a progress or read error.
pub fn close_reader(
    service: &DesktopService,
    write: Option<ProgressWrite>,
    moment: &Moment,
    now: OffsetDateTime,
) -> Result<Refresh, DesktopError> {
    save_progress(service, write)?;
    collect(service, moment, now)
}
