//! Capture, extraction passes and the URL field.

use super::{ActionTicket, Controller, ExtractionTicket, Refresh, View};
use crate::background;
use crate::service::{DesktopError, DesktopService};
use lestuds_core::{ItemId, Medium};
use lestuds_extract::WorkerReport;
use lestuds_store::InsertOutcome;
use time::OffsetDateTime;

/// Maximum number of due extraction jobs one bounded worker pass may claim.
pub const MAX_EXTRACTION_JOBS: usize = 4;

/// How far a keyboard snooze pushes an item.
/// The palette notice after a filing that succeeded while its snapshot went stale.
pub const FILED_REFRESHING: &str = "Filed; refreshing.";

/// The start of the notice when a captured page could not be fetched.
pub(super) const EXTRACTION_FAILED: &str = "Couldn't fetch";

/// The notice while a failed fetch is being retried.
pub(super) const EXTRACTION_RETRYING: &str = "Retrying the fetch";

/// How much of a title the failed-fetch notice quotes.
pub(super) const FAILED_TITLE_CHARS: usize = 28;

/// Capture confirmations. An extraction pass appends its own outcome to these
/// instead of replacing them.
pub(super) const CAPTURE_SAVED: &str = "Saved";

pub(super) const CAPTURE_SAVED_TO_INBOX: &str = "Saved to Inbox";

pub(super) const CAPTURE_ALREADY_IN_INBOX: &str = "Already in your Inbox";

pub(super) const CAPTURE_ALREADY_ON_BENCH: &str = "Already on your Bench";

pub(super) const CAPTURE_BROUGHT_BACK: &str = "Brought back to Inbox";

pub(super) const CAPTURE_ALREADY_ELSEWHERE: &str =
    "Already saved, and not on the Bench or in the Inbox. Press ⌘K to find it.";

pub(super) const CAPTURE_NOTICES: [&str; 6] = [
    CAPTURE_BROUGHT_BACK,
    CAPTURE_SAVED_TO_INBOX,
    CAPTURE_SAVED,
    CAPTURE_ALREADY_IN_INBOX,
    CAPTURE_ALREADY_ON_BENCH,
    CAPTURE_ALREADY_ELSEWHERE,
];

impl Controller {
    /// Whether any inbox capture still waits for extraction.
    #[must_use]
    pub const fn extraction_pending(&self) -> bool {
        self.extraction_pending
    }

    /// Whether an extraction pass is actually running now.
    #[must_use]
    pub const fn extraction_running(&self) -> bool {
        self.extraction_running
    }

    /// Mark the start of one background extraction pass.
    pub const fn begin_extraction_pass(&mut self) {
        self.extraction_running = true;
    }

    /// Mark the running extraction pass finished even when setup failed.
    pub const fn finish_extraction_pass(&mut self) {
        self.extraction_running = false;
    }

    /// Whether any inbox capture failed extraction.
    #[must_use]
    pub const fn extraction_failed(&self) -> bool {
        self.extraction_failed
    }

    /// The URL field's text.
    #[must_use]
    pub fn url_input(&self) -> &str {
        &self.url_input
    }

    /// Whether the URL field has an editing session.
    #[must_use]
    pub const fn url_editing(&self) -> bool {
        self.url_editing
    }

    /// Capture a URL into the inbox and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::capture`] or a refresh error.
    pub fn capture(
        &mut self,
        service: &DesktopService,
        url: &str,
        now: OffsetDateTime,
    ) -> Result<InsertOutcome, DesktopError> {
        let ticket = self.begin_action();
        let result = background::capture(service, url, Medium::Article, &self.moment, now);
        match result {
            Ok((outcome, refresh)) => {
                self.apply_capture_commit(ticket, outcome, refresh);
                Ok(outcome)
            }
            Err(error) => {
                self.fail_capture(ticket, &error);
                Err(error)
            }
        }
    }

    /// Commit a search result brought back to the inbox and show it there.
    pub fn apply_bring_back_commit(
        &mut self,
        ticket: ActionTicket,
        id: ItemId,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.dismiss_search();
        self.set_view(View::Inbox);
        if self.inbox.iter().any(|item| item.id == id) {
            self.inbox_selection = Some(id);
        }
        self.notice = Some(CAPTURE_BROUGHT_BACK.to_owned());
        self.error = None;
        true
    }

    /// Mark one capture attempt in flight, rejecting a duplicate submit.
    ///
    /// Only the current capture task blocks another submit. An item left pending
    /// extraction by an earlier capture does not block a new capture, so retries
    /// and later captures remain possible. A rejected submit leaves a visible
    /// "capture in progress" hint instead of failing silently.
    pub fn begin_capture(&mut self) -> bool {
        if self.capture_in_flight {
            self.notice = Some("capture in progress…".to_owned());
            return false;
        }
        self.capture_in_flight = true;
        self.notice = Some("capturing…".to_owned());
        self.error = None;
        true
    }

    /// Whether a capture submitted from the inline field is still in flight.
    #[must_use]
    pub const fn capture_in_flight(&self) -> bool {
        self.capture_in_flight
    }

    /// Apply a capture performed by a background task.
    pub fn apply_capture(&mut self, outcome: InsertOutcome, refresh: Refresh) {
        let generation = self.begin_action();
        self.apply_capture_commit(generation, outcome, refresh);
    }

    /// Apply a capture only if its ticket and moment/filter are still current.
    pub fn apply_capture_commit(
        &mut self,
        ticket: ActionTicket,
        outcome: InsertOutcome,
        refresh: Refresh,
    ) -> bool {
        self.apply_capture_commit_of(ticket, outcome, refresh, None)
    }

    /// [`Self::apply_capture_commit`] for an item whose id is known (the Add sheet),
    /// so "saved to Inbox" does not depend on a link.
    pub fn apply_capture_commit_of(
        &mut self,
        ticket: ActionTicket,
        outcome: InsertOutcome,
        refresh: Refresh,
        created: Option<ItemId>,
    ) -> bool {
        // Whether a duplicate was active before this refresh tells "already in
        // your Inbox" apart from "brought back" (the service revives done items).
        let was_active = match outcome {
            InsertOutcome::Duplicate(id) => {
                self.inbox.iter().any(|item| item.id == id) || self.bench.row(id).is_some()
            }
            InsertOutcome::Created => false,
        };
        let current = self.apply_action_refresh(ticket, refresh);
        self.capture_in_flight = false;
        if !current {
            return false;
        }
        self.notice = Some(self.capture_notice(outcome, was_active, created));
        self.url_input.clear();
        self.url_editing = false;
        self.error = None;
        true
    }

    /// Say where a capture landed, since a new item is usually in the Inbox, out
    /// of sight of the Bench, and a duplicate may be done, snoozed or filed away.
    pub(super) fn capture_notice(
        &self,
        outcome: InsertOutcome,
        was_active: bool,
        created: Option<ItemId>,
    ) -> String {
        let in_inbox = |id: ItemId| self.inbox.iter().any(|item| item.id == id);
        let notice = match outcome {
            InsertOutcome::Created if created.is_some_and(in_inbox) => CAPTURE_SAVED_TO_INBOX,
            InsertOutcome::Created if created.is_some() => CAPTURE_SAVED,
            InsertOutcome::Created => {
                let key = lestuds_core::canonicalize(self.url_input.trim())
                    .ok()
                    .map(|url| url.key);
                let landed_in_inbox = key.is_some_and(|key| {
                    self.inbox.iter().any(|item| {
                        item.url
                            .as_deref()
                            .and_then(|url| lestuds_core::canonicalize(url).ok())
                            .is_some_and(|url| url.key == key)
                    })
                });
                if landed_in_inbox {
                    CAPTURE_SAVED_TO_INBOX
                } else {
                    CAPTURE_SAVED
                }
            }
            InsertOutcome::Duplicate(id) if in_inbox(id) && !was_active => CAPTURE_BROUGHT_BACK,
            InsertOutcome::Duplicate(id) if in_inbox(id) => CAPTURE_ALREADY_IN_INBOX,
            InsertOutcome::Duplicate(id) if self.bench.row(id).is_some() => {
                CAPTURE_ALREADY_ON_BENCH
            }
            InsertOutcome::Duplicate(_) => CAPTURE_ALREADY_ELSEWHERE,
        };
        notice.to_owned()
    }

    /// The capture confirmation the current notice starts with, if any.
    ///
    /// An extraction pass keeps it and only swaps its own ` · extraction …` suffix.
    pub(super) fn capture_confirmation(&self) -> Option<&'static str> {
        let notice = self.notice.as_deref()?;
        let head = notice.split(" · ").next().unwrap_or(notice);
        CAPTURE_NOTICES
            .iter()
            .copied()
            .find(|capture| *capture == head)
    }

    /// Show an extraction outcome without hiding a capture confirmation.
    /// `Couldn't fetch “Title”` when exactly one captured page failed, else the plain words.
    pub(super) fn extraction_failed_words(&self) -> String {
        let mut failed = self
            .inbox
            .iter()
            .filter(|item| item.extraction_status == lestuds_core::ExtractionStatus::Failed);
        match (failed.next(), failed.next()) {
            (Some(item), None) => {
                let title = item.title.trim();
                if title.chars().count() > FAILED_TITLE_CHARS {
                    format!(
                        "{EXTRACTION_FAILED} “{}…”",
                        crate::app::view::cut_at_grapheme(title, FAILED_TITLE_CHARS)
                    )
                } else {
                    format!("{EXTRACTION_FAILED} “{title}”")
                }
            }
            _ => format!("{EXTRACTION_FAILED} the page"),
        }
    }

    pub(super) fn set_extraction_notice(&mut self, extraction: &str) {
        self.notice = Some(self.capture_confirmation().map_or_else(
            || extraction.to_owned(),
            |capture| format!("{capture} · {extraction}"),
        ));
    }

    /// Record a failed capture and recompute extraction flags.
    ///
    /// The in-flight guard is always released, but a retired capture failure
    /// leaves the newest action's error and notice untouched.
    pub fn fail_capture(&mut self, ticket: ActionTicket, error: &DesktopError) {
        self.capture_in_flight = false;
        self.update_extraction_flags();
        if self.action_is_current(ticket) {
            self.notice = None;
            self.report_error(error);
        } else if matches!(
            self.notice.as_deref(),
            Some("capturing…" | "capture in progress…")
        ) {
            // Clear this capture's own phase hints, but leave any newer banner.
            self.notice = None;
        }
    }

    /// Start an extraction pass and capture the state its snapshot must match.
    ///
    /// The monotonic pass generation means a newer pass retires an older one even
    /// when the older pass finishes later.
    pub const fn begin_extraction(&mut self) -> ExtractionTicket {
        self.extraction_generation = self.extraction_generation.wrapping_add(1);
        self.begin_extraction_pass();
        ExtractionTicket {
            pass: self.extraction_generation,
            filter: self.filter_generation,
            actions_committed: self.action_commit_generation,
        }
    }

    /// Apply an extraction result if its pass, filter and action generation match.
    ///
    /// The apply token is minted *after* the snapshot was collected, so a fresher
    /// extraction snapshot wins over an event refresh that began mid-pass. A
    /// filter change, a committed user action, or a newer extraction pass retires
    /// this result. The notice and running indicator are written only by the
    /// current pass, so a retired pass cannot overwrite a newer banner.
    pub fn apply_extraction_result(
        &mut self,
        ticket: ExtractionTicket,
        report: &Result<WorkerReport, DesktopError>,
        refresh: Result<Refresh, DesktopError>,
    ) -> bool {
        // The newest pass by number owns the running indicator even when a filter
        // change or a committed action retired its snapshot. An older pass must
        // leave a newer pass's indicator alone.
        if ticket.pass != self.extraction_generation {
            return false;
        }
        self.extraction_running = false;
        if !self.extraction_is_current(ticket) {
            return false;
        }

        let refresh_failed = match refresh {
            Ok(refresh) => {
                // Only a successful snapshot retires earlier event refreshes.
                self.begin_refresh();
                self.apply_refresh(refresh);
                false
            }
            Err(error) => {
                // A refresh failure is reported without bumping the generation:
                // a good event snapshot collected after it must still apply.
                self.report_error(&error);
                true
            }
        };

        match report {
            Ok(report) => {
                if report.dead > 0 {
                    let words = self.extraction_failed_words();
                    self.set_extraction_notice(&words);
                } else if report.retried > 0 {
                    self.set_extraction_notice(EXTRACTION_RETRYING);
                } else {
                    // A clean pass drops its own suffix but keeps a confirmation.
                    self.notice = self.capture_confirmation().map(str::to_owned);
                }
                if !refresh_failed {
                    self.error = None;
                }
            }
            Err(error) => {
                if !refresh_failed {
                    self.report_error(error);
                }
            }
        }
        true
    }

    /// Report an extraction setup failure if its pass is still valid.
    pub fn report_extraction_error(
        &mut self,
        ticket: ExtractionTicket,
        error: &DesktopError,
    ) -> bool {
        if ticket.pass != self.extraction_generation {
            return false;
        }
        self.extraction_running = false;
        if !self.extraction_is_current(ticket) {
            return false;
        }
        self.report_error(error);
        true
    }

    pub(super) const fn extraction_is_current(&self, ticket: ExtractionTicket) -> bool {
        ticket.pass == self.extraction_generation
            && ticket.filter == self.filter_generation
            && ticket.actions_committed == self.action_commit_generation
    }

    /// Run one bounded extraction pass and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns a worker, storage or refresh error.
    pub fn extract_pending(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<WorkerReport, DesktopError> {
        let ticket = self.begin_extraction();
        let (report, refresh) = background::extract_and_refresh_gated(
            service,
            &self.moment,
            now,
            MAX_EXTRACTION_JOBS,
            &self.extraction_gate,
        );
        self.apply_extraction_result(ticket, &report, refresh);
        report
    }

    /// Begin editing the inline URL field.
    pub fn begin_url_edit(&mut self) {
        self.url_editing = true;
        self.error = None;
    }

    /// Discard the inline URL field and stop editing.
    pub fn cancel_url_edit(&mut self) {
        self.url_input.clear();
        self.url_editing = false;
    }

    pub(super) fn update_extraction_flags(&mut self) {
        self.extraction_pending = self
            .inbox
            .iter()
            .any(|item| item.extraction_status == lestuds_core::ExtractionStatus::Pending);
        self.extraction_failed = self
            .inbox
            .iter()
            .any(|item| item.extraction_status == lestuds_core::ExtractionStatus::Failed);
    }
}
