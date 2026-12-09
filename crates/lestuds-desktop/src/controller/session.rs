//! A controller bound to its own service, for hosts that drive actions synchronously.
//!
//! The [`Controller`] is pure session state: it holds no store handle, so the
//! native shell passes the service it shares with its worker jobs to each call.
//! `Session` pairs a controller with a service of its own so tests and scripted
//! drivers can call the synchronous actions without threading the service through
//! every call. It derefs to the controller for everything that needs no service.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lestuds_core::{ItemId, SectionId};
use lestuds_extract::WorkerReport;
use lestuds_store::{InsertOutcome, MoveDirection, MoveOutcome, Store};
use time::OffsetDateTime;

use super::Controller;
use crate::service::{DesktopError, DesktopService};

/// A [`Controller`] together with the service its synchronous actions run against.
pub struct Session {
    controller: Controller,
    service: DesktopService,
    home: PathBuf,
}

impl Deref for Session {
    type Target = Controller;

    fn deref(&self) -> &Controller {
        &self.controller
    }
}

impl DerefMut for Session {
    fn deref_mut(&mut self) -> &mut Controller {
        &mut self.controller
    }
}

impl Session {
    /// Open the shared database and load an initial session snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub fn open(home: &Path) -> Result<Self, DesktopError> {
        let service = DesktopService::open(home)?;
        let controller = Controller::open(home, &service)?;
        Ok(Self {
            controller,
            service,
            home: home.to_path_buf(),
        })
    }

    /// The home directory this session uses.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The service the synchronous actions run against.
    #[must_use]
    pub const fn service(&self) -> &DesktopService {
        &self.service
    }

    /// A cheap clone of the service for a worker job.
    #[must_use]
    pub fn service_handle(&self) -> DesktopService {
        self.service.clone()
    }

    /// The shared store handle, for hosting the API over the same database.
    #[must_use]
    pub fn store(&self) -> Arc<Store> {
        Arc::clone(self.service.store())
    }

    /// Split into the pure controller and the service it ran against.
    #[must_use]
    pub fn into_parts(self) -> (Controller, DesktopService) {
        (self.controller, self.service)
    }

    /// Move the selected queued item one row within its estimate group.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSelection`] without a bench row, or a reorder
    /// or refresh error. A reading row is gated before the write; a store
    /// rejection is a notice, not an error banner.
    pub fn move_selected(
        &mut self,
        direction: MoveDirection,
        now: OffsetDateTime,
    ) -> Result<MoveOutcome, DesktopError> {
        self.controller.move_selected(&self.service, direction, now)
    }

    /// Capture a URL into the inbox and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::capture`] or a refresh error.
    pub fn capture(
        &mut self,
        url: &str,
        now: OffsetDateTime,
    ) -> Result<InsertOutcome, DesktopError> {
        self.controller.capture(&self.service, url, now)
    }

    /// Run one bounded extraction pass and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns a worker, storage or refresh error.
    pub fn extract_pending(&mut self, now: OffsetDateTime) -> Result<WorkerReport, DesktopError> {
        self.controller.extract_pending(&self.service, now)
    }

    /// Load a non-article item's detail screen by id.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::detail`] or a refresh error.
    pub fn open_detail(&mut self, id: ItemId, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.open_detail(&self.service, id, now)
    }

    /// Persist the active detail field through the narrow store method.
    ///
    /// Page fields are validated before any write: both values must parse,
    /// the total must be positive, and the page may not exceed it. A rejected
    /// value records an inline error and leaves the editor open with its text.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store write or the refresh read.
    pub fn detail_save_active(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.detail_save_active(&self.service, now)
    }

    /// Mark a video or paper watched/read at full progress.
    ///
    /// # Errors
    ///
    /// Returns a state, progress or refresh error.
    pub fn detail_mark_consumed(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.detail_mark_consumed(&self.service, now)
    }

    /// Set the focus to `section`, or clear it with `None`, then refresh.
    ///
    /// An explicit foreground write supersedes any queued toggle and clears it
    /// so a later commit cannot fire a contradicting write.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error; an unknown or archived lane leaves the
    /// previous focus untouched because the store rolls the clear back.
    pub fn set_focus(
        &mut self,
        section: Option<SectionId>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.controller.set_focus(&self.service, section, now)
    }

    /// Focus the selected bench row's lane, or clear the focus when it is set.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error.
    pub fn toggle_focus(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.toggle_focus(&self.service, now)
    }

    /// Toggle focus for one explicit lane, used by the Settings star.
    ///
    /// This shares the same committed/pending/queued request path as the bench
    /// key, so a star click and an `f` press can never write two different focus
    /// values from stale snapshots.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error.
    pub fn toggle_section_focus(
        &mut self,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.controller
            .toggle_section_focus(&self.service, section, now)
    }

    /// Move an inbox item into a section lane and refresh.
    ///
    /// # Errors
    ///
    /// Returns a triage or refresh error.
    pub fn triage(
        &mut self,
        id: ItemId,
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.controller
            .triage(&self.service, id, section, estimate, now)
    }

    /// Triage the selected inbox batch into `section`.
    ///
    /// The synchronous test path awaits nothing: it records the returned lane
    /// with the blocking helper. The native shell uses the async
    /// [`crate::background::triage_many`] instead.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSection`] for an unknown lane, a triage error
    /// when any item is no longer in the inbox, or a refresh error.
    pub fn triage_batch(
        &mut self,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<usize, DesktopError> {
        self.controller.triage_batch(&self.service, section, now)
    }

    /// Mark the selected bench or reader item done.
    ///
    /// # Errors
    ///
    /// Returns a progress, completion or refresh error.
    pub fn complete_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.complete_selected(&self.service, now)
    }

    /// Hide the selected bench or reader item for a day.
    ///
    /// # Errors
    ///
    /// Returns a progress, snooze or refresh error.
    pub fn snooze_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.snooze_selected(&self.service, now)
    }

    /// Open the selected bench item by its medium.
    ///
    /// Articles open in the offline reader; every other medium loads its
    /// detail screen from the selected row's id, so the route can never reuse a
    /// previous detail item.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSelection`] without a bench selection, the same
    /// errors as [`DesktopService::open_article`] or
    /// [`Controller::open_detail`], or a refresh error.
    pub fn open_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.open_selected(&self.service, now)
    }

    /// Flush a recorded scroll fraction once the debounce has elapsed.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::save_progress`].
    pub fn tick(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.tick(&self.service, now)
    }

    /// Close the reader, flushing its newest recorded progress.
    ///
    /// # Errors
    ///
    /// Returns a progress-write or refresh error.
    pub fn close_reader(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.close_reader(&self.service, now)
    }

    /// Flush the reader's newest progress during window teardown.
    ///
    /// This is the single acknowledged synchronous write on the teardown path:
    /// the window is going away before the debounce can fire, so the final value
    /// must reach the database before the process exits.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::save_progress`].
    pub fn flush_reader_on_close(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.flush_reader_on_close(&self.service, now)
    }

    /// Reload bench, inbox and sections through the session's own service.
    ///
    /// # Errors
    ///
    /// Returns an error if a snapshot cannot be read.
    pub fn refresh(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.refresh(&self.service, now)
    }

    /// Accept the selected suggestion or verdict synchronously.
    ///
    /// Native views call [`Controller::prepare_review_accept`] and run the
    /// returned decision on their background executor instead.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn accept_review_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.accept_review_selected(&self.service, now)
    }

    /// Reject the selected suggestion or dismiss the selected verdict synchronously.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn reject_review_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.reject_review_selected(&self.service, now)
    }

    /// Arm or execute the delete-verdict confirmation synchronously.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the confirmed delete.
    pub fn confirm_delete_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.confirm_delete_selected(&self.service, now)
    }

    /// Poll the active run once and update the notice.
    ///
    /// A poll that cannot read the run clears the running notice instead of
    /// leaving it stuck.
    ///
    /// # Errors
    ///
    /// Returns an error if the run row cannot be read.
    pub fn refresh_run_notice(&mut self) -> Result<(), DesktopError> {
        self.controller.refresh_run_notice(&self.service)
    }

    /// Run the current query through local FTS and apply its snapshot.
    ///
    /// This is the synchronous test/controller path. Native views call
    /// [`crate::background::search`] on their executor and then
    /// [`Controller::apply_search_results`].
    ///
    /// # Errors
    ///
    /// Returns the search or read error.
    pub fn search(&mut self, now: OffsetDateTime) -> Result<usize, DesktopError> {
        self.controller.search(&self.service, now)
    }

    /// Activate the selected palette result synchronously.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::open_article`],
    /// [`Controller::open_detail`], or a refresh error.
    pub fn activate_search_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.activate_search_selected(&self.service, now)
    }

    /// Mark the selected palette result done and drop its row.
    ///
    /// # Errors
    ///
    /// Returns the completion or refresh error; the palette stays open.
    pub fn complete_search_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.controller.complete_search_selected(&self.service, now)
    }
}
