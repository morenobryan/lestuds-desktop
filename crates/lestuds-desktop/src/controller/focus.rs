//! Moment filters and section focus.

use super::{ActionTicket, Controller, Refresh};
use crate::background;
use crate::service::{DesktopError, DesktopService};
use lestuds_core::{Place, Section, SectionId};
use time::OffsetDateTime;

/// A focus value requested by a toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusChange {
    /// Focus this section.
    Set(SectionId),
    /// Clear the focus.
    Clear,
}

impl FocusChange {
    /// Convert from the store's optional focus value.
    #[must_use]
    pub const fn from_value(value: Option<SectionId>) -> Self {
        match value {
            Some(id) => Self::Set(id),
            None => Self::Clear,
        }
    }

    /// Convert to the store's optional focus value.
    #[must_use]
    pub const fn value(self) -> Option<SectionId> {
        match self {
            Self::Set(id) => Some(id),
            Self::Clear => None,
        }
    }
}

/// The next focus value for a toggle.
///
/// Shared by the synchronous controller and the native background action so
/// both shipped and test paths make the same decision.
#[must_use]
pub fn focus_toggle_target(current: Option<SectionId>, target: SectionId) -> Option<SectionId> {
    if current == Some(target) {
        None
    } else {
        Some(target)
    }
}

impl Controller {
    /// Change the place filter without touching the database.
    pub fn set_place(&mut self, place: Place) {
        if self.moment.place != place {
            self.moment.place = place;
            self.filter_generation = self.filter_generation.wrapping_add(1);
        }
    }

    /// Change the section filter without touching the database.
    pub fn set_section(&mut self, section: Option<SectionId>) {
        if self.moment.section != section {
            self.moment.section = section;
            self.filter_generation = self.filter_generation.wrapping_add(1);
        }
    }

    /// Cycle the section filter through `all` and each known section.
    pub fn cycle_section(&mut self) {
        let mut options: Vec<Option<SectionId>> = vec![None];
        options.extend(self.sections.iter().map(|section| Some(section.id)));
        let current = options
            .iter()
            .position(|option| *option == self.moment.section)
            .unwrap_or(0);
        let next_index = (current + 1) % options.len();
        let next = options.get(next_index).copied().flatten();
        self.set_section(next);
    }

    /// The section currently marked as the focus, if any.
    #[must_use]
    pub fn focus_section(&self) -> Option<&Section> {
        self.sections.iter().find(|section| section.is_focus)
    }

    /// The bench header label for the committed focus.
    #[must_use]
    pub fn focus_label(&self) -> String {
        self.focus_section().map_or_else(
            || "No focus".to_owned(),
            |section| format!("Focus: {}", section.name),
        )
    }

    /// The lane of the selected bench row, the target of the focus action.
    #[must_use]
    pub fn focus_target(&self) -> Option<SectionId> {
        self.bench_selection
            .and_then(|id| self.bench.row(id))
            .and_then(|row| row.section_id)
    }

    /// Require a selected lane item for focus, or record a hint.
    pub fn require_focus_target(&mut self) -> Option<SectionId> {
        let target = self.focus_target();
        if target.is_none() {
            self.notice = Some("Select a lane item to focus its lane.".to_owned());
        }
        target
    }

    /// Ask for a focus toggle on `target`.
    ///
    /// The decision uses the committed focus plus any request already in
    /// flight, so a fast double toggle computes `set` then `clear` instead of
    /// computing `set` twice from a stale snapshot. Returns the value to write
    /// now, or `None` when a request was queued behind the in-flight one.
    pub fn focus_toggle_request(&mut self, target: SectionId) -> Option<FocusChange> {
        let current = self
            .focus_queued
            .or(self.focus_pending)
            .map_or(self.focus_committed, FocusChange::value);
        let next = FocusChange::from_value(focus_toggle_target(current, target));
        if self.focus_pending.is_some() {
            self.focus_queued = Some(next);
            return None;
        }
        self.focus_queued = None;
        self.focus_pending = Some(next);
        Some(next)
    }

    /// The focus request waiting behind the in-flight one, for tests.
    #[must_use]
    pub const fn queued_focus(&self) -> Option<FocusChange> {
        self.focus_queued
    }

    /// The focus request currently being written, for tests.
    #[must_use]
    pub const fn pending_focus(&self) -> Option<FocusChange> {
        self.focus_pending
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
        service: &DesktopService,
        section: Option<SectionId>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.focus_queued = None;
        self.focus_pending = Some(FocusChange::from_value(section));
        self.dispatch_focus(service, section, now)
            .map(|_promoted| ())
    }

    /// Focus the selected bench row's lane, or clear the focus when it is set.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error.
    pub fn toggle_focus(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(target) = self.require_focus_target() else {
            return Ok(());
        };
        self.toggle_section_focus(service, target, now)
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
        service: &DesktopService,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(mut next) = self.focus_toggle_request(section) else {
            return Ok(());
        };
        loop {
            let Some(promoted) = self.dispatch_focus(service, next.value(), now)? else {
                break;
            };
            next = promoted;
        }
        Ok(())
    }

    pub(super) fn dispatch_focus(
        &mut self,
        service: &DesktopService,
        next: Option<SectionId>,
        now: OffsetDateTime,
    ) -> Result<Option<FocusChange>, DesktopError> {
        let ticket = self.begin_action();
        match background::set_focus(service, next, &self.moment, now) {
            Ok(refresh) => Ok(self.apply_focus_commit(ticket, refresh, next)),
            Err(error) => {
                if self.focus_pending == Some(FocusChange::from_value(next)) {
                    self.focus_pending = None;
                    self.focus_queued = None;
                }
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a focus change performed by a background task.
    ///
    /// Returns the queued follow-up request that was promoted, if any.
    pub fn apply_focus(
        &mut self,
        requested: Option<SectionId>,
        refresh: Refresh,
    ) -> Option<FocusChange> {
        let ticket = self.begin_action();
        self.apply_focus_commit(ticket, refresh, requested)
    }

    /// Apply a focus change only if its ticket and moment/filter are current.
    ///
    /// Every terminal commit releases the in-flight slot. A stale snapshot still
    /// clears its own pending request and promotes a queued press, so the next
    /// `f` always writes instead of leaking the slot. The promoted request is
    /// returned for the caller to execute.
    pub fn apply_focus_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        requested: Option<SectionId>,
    ) -> Option<FocusChange> {
        let applied = self.action_is_current(ticket) && self.apply_action_refresh(ticket, refresh);
        let own = FocusChange::from_value(requested);
        if self.focus_pending == Some(own) {
            self.focus_pending = None;
            if let Some(next) = self.focus_queued.take() {
                self.focus_pending = Some(next);
            }
            if applied {
                self.error = None;
            }
            return self.focus_pending;
        }
        if applied {
            self.error = None;
        }
        None
    }

    /// Report a failed focus write, clearing its pending and queued requests.
    ///
    /// The slot is released even when another action retired the ticket, as long
    /// as the pending request is still this write's; otherwise a failed task
    /// could leak the slot forever and stop `f`.
    pub fn report_focus_error(
        &mut self,
        ticket: ActionTicket,
        error: &DesktopError,
        requested: Option<SectionId>,
    ) -> bool {
        if self.focus_pending == Some(FocusChange::from_value(requested)) {
            self.focus_pending = None;
            self.focus_queued = None;
        }
        if !self.action_is_current(ticket) {
            return false;
        }
        self.report_error(error);
        true
    }

    pub(super) fn sync_focus_committed(&mut self) {
        self.focus_committed = self
            .sections
            .iter()
            .find(|section| section.is_focus)
            .map(|section| section.id);
    }
}
