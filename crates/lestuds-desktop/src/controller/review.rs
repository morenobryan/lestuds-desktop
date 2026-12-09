//! The review queue, refresh runs and run notices.

use super::{normalized_key, ActionTicket, Controller, KeyAction, Refresh, View};
use crate::background;
use crate::review::{ReviewDecision, ReviewSnapshot, SuggestionRow, VerdictRow};
use crate::service::{DesktopError, DesktopService};
use lestuds_api::{RunTrigger, RunTriggerError};
use lestuds_core::{Section, SectionId};
use lestuds_store::{Run, RunId, RunKind, RunStatus, VerdictAction};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// Which review column is showing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewTab {
    /// Pending refresh suggestions.
    #[default]
    Suggestions,
    /// Pending audit verdicts.
    Verdicts,
}

/// A review decision reserved under one action ticket.
///
/// Only one review decision may be in flight at a time. The ticket is accepted
/// only while the action generation and the moment/filter generation are still
/// current, so an event refresh started before the decision cannot restore a
/// decided row and two decisions cannot apply out of order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewTicket {
    /// The decision the worker should execute.
    pub decision: ReviewDecision,
    pub(super) ticket: ActionTicket,
}

/// What a run row update did to the visible notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunUpdate {
    /// The run is still executing.
    Running,
    /// The run reached a terminal row.
    Terminal,
    /// A newer run replaced this one, so the notice was left alone.
    Stale,
}

/// The run-status line under the Review trigger buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunNotice {
    /// The command was started and is still executing.
    Running {
        /// Refresh or audit.
        kind: RunKind,
        /// The section display name.
        section: String,
        /// The created run.
        run_id: RunId,
    },
    /// The command finished; proposals may have been posted.
    Finished {
        /// Refresh or audit.
        kind: RunKind,
        /// The section display name.
        section: String,
        /// The terminal run.
        run_id: RunId,
        /// How many suggestions or verdicts the run recorded.
        proposals: u32,
        /// The bounded output tail, when the command produced one.
        log: Option<String>,
    },
    /// The command failed, timed out or was interrupted.
    Failed {
        /// Refresh or audit.
        kind: RunKind,
        /// The section display name.
        section: String,
        /// The terminal run.
        run_id: RunId,
        /// The bounded output tail or failure explanation.
        log: Option<String>,
    },
    /// The trigger itself was rejected before a run started.
    Error {
        /// Refresh or audit.
        kind: RunKind,
        /// A user-facing reason.
        message: String,
    },
}

/// The run named by its outcome, matching the Review buttons.
pub(super) const fn run_gerund(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Refresh => "finding new items",
        RunKind::Audit => "checking for outdated items",
    }
}

/// The same phrase capitalised for the start of a sentence.
pub(super) const fn run_title(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Refresh => "Finding new items",
        RunKind::Audit => "Checking for outdated items",
    }
}

impl RunNotice {
    /// A one-line description for the review banner.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Running { kind, section, .. } => {
                format!("{} for {section}…", run_title(*kind))
            }
            Self::Finished {
                kind,
                section,
                proposals,
                ..
            } => format!(
                "Finished {} for {section}: {proposals} proposal{}",
                run_gerund(*kind),
                if *proposals == 1 { "" } else { "s" }
            ),
            Self::Failed { kind, section, .. } => {
                format!("{} failed for {section}", run_title(*kind))
            }
            Self::Error { kind, message } => {
                format!("{} could not start: {message}", run_title(*kind))
            }
        }
    }

    /// The bounded log tail, when the terminal notice carries one.
    #[must_use]
    pub fn log(&self) -> Option<&str> {
        match self {
            Self::Finished { log, .. } | Self::Failed { log, .. } => log.as_deref(),
            Self::Running { .. } | Self::Error { .. } => None,
        }
    }
}

/// The interactive state of the freshness review screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewState {
    /// Pending suggestions and verdicts, oldest first.
    pub queue: ReviewSnapshot,
    /// The visible column.
    pub tab: ReviewTab,
    /// The selected suggestion on the Suggestions tab.
    pub selected_suggestion: Option<lestuds_store::SuggestionId>,
    /// The selected verdict on the Verdicts tab.
    pub selected_verdict: Option<lestuds_store::VerdictId>,
    /// Whether a delete verdict is waiting for its second `d`.
    pub confirm_delete: bool,
    /// The exact verdict that armed [`ReviewState::confirm_delete`].
    pub confirm_delete_for: Option<lestuds_store::VerdictId>,
    /// Restrict rows and trigger buttons to one section; `None` shows all.
    pub section_filter: Option<SectionId>,
    /// The newest hint or action result.
    pub notice: Option<String>,
    /// Whether [`ReviewState::notice`] confirms a success rather than warns.
    pub notice_confirmed: bool,
    /// The newest refresh/audit run status.
    pub run: Option<RunNotice>,
}

impl Default for ReviewState {
    fn default() -> Self {
        Self {
            queue: ReviewSnapshot::default(),
            tab: ReviewTab::Suggestions,
            selected_suggestion: None,
            selected_verdict: None,
            confirm_delete: false,
            confirm_delete_for: None,
            section_filter: None,
            notice: None,
            notice_confirmed: false,
            run: None,
        }
    }
}

impl Controller {
    /// The interactive review state.
    #[must_use]
    pub const fn review(&self) -> &ReviewState {
        &self.review
    }

    /// Pending suggestions visible under the active lane filter.
    #[must_use]
    pub fn review_suggestion_count(&self) -> usize {
        self.review
            .queue
            .suggestions
            .iter()
            .filter(|row| self.review_filter_allows(row.suggestion.section_id))
            .count()
    }

    /// Pending verdicts visible under the active lane filter.
    #[must_use]
    pub fn review_verdict_count(&self) -> usize {
        self.review
            .queue
            .verdicts
            .iter()
            .filter(|row| {
                row.section_id
                    .is_none_or(|section| self.review_filter_allows(section))
            })
            .count()
    }

    /// Pending rows visible under the active lane filter.
    #[must_use]
    pub fn review_pending_count(&self) -> usize {
        self.review_suggestion_count() + self.review_verdict_count()
    }

    /// Pending rows across every lane, for the Review nav badge.
    #[must_use]
    pub const fn review_total_pending_count(&self) -> usize {
        self.review.queue.pending_count()
    }

    /// Pending suggestions after applying the section filter.
    #[must_use]
    pub fn review_suggestions(&self) -> Vec<SuggestionRow> {
        self.review
            .queue
            .suggestions
            .iter()
            .filter(|row| self.review_filter_allows(row.suggestion.section_id))
            .cloned()
            .collect()
    }

    /// Pending verdicts after applying the section filter.
    #[must_use]
    pub fn review_verdicts(&self) -> Vec<VerdictRow> {
        self.review
            .queue
            .verdicts
            .iter()
            .filter(|row| {
                row.section_id
                    .is_none_or(|section| self.review_filter_allows(section))
            })
            .cloned()
            .collect()
    }

    /// The section a Refresh/Audit button targets.
    ///
    /// The lane filter is the explicit target; with `All` selected there is no
    /// command target and the view explains how to choose one.
    #[must_use]
    pub fn review_section(&self) -> Option<Section> {
        self.review
            .section_filter
            .and_then(|id| self.sections.iter().find(|section| section.id == id))
            .cloned()
    }

    /// Restrict the queue and trigger buttons to one section.
    pub fn set_review_section(&mut self, section: Option<SectionId>) {
        self.review.section_filter = section;
        self.clear_delete_confirmation();
        self.ensure_review_filter();
        self.ensure_review_selections();
    }

    /// Show one review column.
    pub fn set_review_tab(&mut self, tab: ReviewTab) {
        self.review.tab = tab;
        self.clear_delete_confirmation();
        self.review.notice = None;
        self.ensure_review_selections();
    }

    /// Toggle between Suggestions and Verdicts.
    pub fn toggle_review_tab(&mut self) {
        self.set_review_tab(match self.review.tab {
            ReviewTab::Suggestions => ReviewTab::Verdicts,
            ReviewTab::Verdicts => ReviewTab::Suggestions,
        });
    }

    /// Adopt the hosted API's command trigger.
    pub fn set_run_trigger(&mut self, trigger: Option<RunTrigger>) {
        self.run_trigger = trigger;
    }

    /// A clone of the hosted command trigger, if the API is running.
    #[must_use]
    pub fn run_trigger(&self) -> Option<RunTrigger> {
        self.run_trigger.clone()
    }

    /// Select a suggestion by id, if it is visible.
    pub fn select_suggestion(&mut self, id: lestuds_store::SuggestionId) {
        if self.review_suggestion_ids().contains(&id) {
            self.review.selected_suggestion = Some(id);
            self.clear_delete_confirmation();
        }
    }

    /// Select a verdict by id, if it is visible.
    ///
    /// Selecting the row that is already selected is a no-op, so a row action
    /// that selects before deciding (the native Accept/Confirm button) cannot
    /// disarm the delete confirmation its earlier click armed.
    pub fn select_verdict(&mut self, id: lestuds_store::VerdictId) {
        if self.review_verdict_ids().contains(&id) && self.review.selected_verdict != Some(id) {
            self.review.selected_verdict = Some(id);
            self.clear_delete_confirmation();
        }
    }

    /// Move the selection down in the active review tab.
    pub fn select_review_next(&mut self) {
        match self.review.tab {
            ReviewTab::Suggestions => {
                let ids = self.review_suggestion_ids();
                if ids.is_empty() {
                    return;
                }
                let current = self
                    .review
                    .selected_suggestion
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let next = current.map_or(0, |index| (index + 1) % ids.len());
                self.review.selected_suggestion = ids.get(next).copied();
            }
            ReviewTab::Verdicts => {
                let ids = self.review_verdict_ids();
                if ids.is_empty() {
                    return;
                }
                let current = self
                    .review
                    .selected_verdict
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let next = current.map_or(0, |index| (index + 1) % ids.len());
                self.review.selected_verdict = ids.get(next).copied();
            }
        }
        self.clear_delete_confirmation();
    }

    /// Move the selection up in the active review tab.
    pub fn select_review_prev(&mut self) {
        match self.review.tab {
            ReviewTab::Suggestions => {
                let ids = self.review_suggestion_ids();
                if ids.is_empty() {
                    return;
                }
                let last = ids.len().saturating_sub(1);
                let current = self
                    .review
                    .selected_suggestion
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
                self.review.selected_suggestion = ids.get(previous).copied();
            }
            ReviewTab::Verdicts => {
                let ids = self.review_verdict_ids();
                if ids.is_empty() {
                    return;
                }
                let last = ids.len().saturating_sub(1);
                let current = self
                    .review
                    .selected_verdict
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
                self.review.selected_verdict = ids.get(previous).copied();
            }
        }
        self.clear_delete_confirmation();
    }

    /// Prepare the accept action for the selected row.
    ///
    /// A delete verdict is never accepted without confirmation: the first call
    /// only arms the confirmation and returns `None`; the second returns the
    /// confirmed decision. A second decision cannot start while one is in
    /// flight, so a double press is a silent no-op.
    pub fn prepare_review_accept(&mut self) -> Option<ReviewTicket> {
        if self.review_in_flight.is_some() {
            return None;
        }
        match self.review.tab {
            ReviewTab::Suggestions => {
                let decision = ReviewDecision::AcceptSuggestion(self.review.selected_suggestion?);
                Some(self.reserve_review_decision(decision))
            }
            ReviewTab::Verdicts => {
                let id = self.review.selected_verdict?;
                let row = self
                    .review
                    .queue
                    .verdicts
                    .iter()
                    .find(|row| row.verdict.id == id)?;
                let action = row.verdict.proposed_action;
                if matches!(action, VerdictAction::Delete | VerdictAction::Archive) {
                    if self.review.confirm_delete_for == Some(id) {
                        Some(self.reserve_review_decision(ReviewDecision::AcceptVerdict {
                            id,
                            confirm_delete: action == VerdictAction::Delete,
                        }))
                    } else {
                        self.arm_delete_confirmation(id, action);
                        None
                    }
                } else {
                    Some(self.reserve_review_decision(ReviewDecision::AcceptVerdict {
                        id,
                        confirm_delete: false,
                    }))
                }
            }
        }
    }

    /// Prepare the reject/dismiss action for the selected row.
    pub fn prepare_review_reject(&mut self) -> Option<ReviewTicket> {
        if self.review_in_flight.is_some() {
            return None;
        }
        self.clear_delete_confirmation();
        let decision = match self.review.tab {
            ReviewTab::Suggestions => {
                ReviewDecision::RejectSuggestion(self.review.selected_suggestion?)
            }
            ReviewTab::Verdicts => ReviewDecision::DismissVerdict(self.review.selected_verdict?),
        };
        Some(self.reserve_review_decision(decision))
    }

    /// Prepare a delete confirmation: arm on the first press, execute on the second.
    pub fn prepare_review_delete(&mut self) -> Option<ReviewTicket> {
        if self.review_in_flight.is_some() || self.review.tab != ReviewTab::Verdicts {
            return None;
        }
        let id = self.review.selected_verdict?;
        let row = self
            .review
            .queue
            .verdicts
            .iter()
            .find(|row| row.verdict.id == id)?;
        if row.verdict.proposed_action != VerdictAction::Delete {
            self.review.notice = Some("The selected verdict is not a delete.".to_owned());
            self.review.notice_confirmed = false;
            return None;
        }
        if self.review.confirm_delete_for == Some(id) {
            Some(self.reserve_review_decision(ReviewDecision::AcceptVerdict {
                id,
                confirm_delete: true,
            }))
        } else {
            self.arm_delete_confirmation(id, VerdictAction::Delete);
            None
        }
    }

    pub(super) const fn reserve_review_decision(
        &mut self,
        decision: ReviewDecision,
    ) -> ReviewTicket {
        let ticket = ReviewTicket {
            decision,
            ticket: self.begin_action(),
        };
        self.review_in_flight = Some(ticket);
        self.clear_delete_confirmation();
        ticket
    }

    /// Accept the selected suggestion or verdict synchronously.
    ///
    /// Native views call [`Controller::prepare_review_accept`] and run the
    /// returned decision on their background executor instead.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn accept_review_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(ticket) = self.prepare_review_accept() else {
            return Ok(());
        };
        let result = background::review_decision(service, ticket.decision, &self.moment, now);
        self.apply_review_decision_result(ticket, result)
    }

    /// Reject the selected suggestion or dismiss the selected verdict synchronously.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn reject_review_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(ticket) = self.prepare_review_reject() else {
            return Ok(());
        };
        let result = background::review_decision(service, ticket.decision, &self.moment, now);
        self.apply_review_decision_result(ticket, result)
    }

    /// Arm or execute the delete-verdict confirmation synchronously.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the confirmed delete.
    pub fn confirm_delete_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(ticket) = self.prepare_review_delete() else {
            return Ok(());
        };
        let result = background::review_decision(service, ticket.decision, &self.moment, now);
        self.apply_review_decision_result(ticket, result)
    }

    /// Apply a decision performed by a background task.
    ///
    /// # Errors
    ///
    /// Returns the store or read error that rejected the decision.
    pub fn apply_review_decision_result(
        &mut self,
        ticket: ReviewTicket,
        result: Result<Refresh, DesktopError>,
    ) -> Result<(), DesktopError> {
        if self.review_in_flight != Some(ticket) {
            // A duplicate result, or one retired by a newer action, is inert.
            return Ok(());
        }
        let decision = ticket.decision;
        let old_index = self.decision_index(decision);
        let outcome = match result {
            Ok(refresh) => {
                if self.apply_action_refresh(ticket.ticket, refresh) {
                    self.clear_delete_confirmation();
                    self.select_review_successor(decision.is_suggestion(), old_index);
                    self.review.notice = Some(decision.success_notice().to_owned());
                    self.review.notice_confirmed = true;
                    self.error = None;
                }
                // When a newer action retired this snapshot, keep the last good
                // queue rather than applying a stale one.
                Ok(())
            }
            Err(error) if self.action_is_current(ticket.ticket) => {
                self.report_error(&error);
                Err(error)
            }
            Err(_) => Ok(()),
        };
        if self.review_in_flight == Some(ticket) {
            self.review_in_flight = None;
        }
        outcome
    }

    /// Start a refresh/audit run for `section` synchronously.
    ///
    /// Native views clone [`Controller::run_trigger`] and call the trigger on
    /// their background executor instead.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::RunTriggerUnavailable`] without a hosted API, or
    /// the trigger error when the section/command cannot run.
    pub fn trigger_run(&mut self, kind: RunKind, section: &Section) -> Result<(), DesktopError> {
        let Some(trigger) = self.run_trigger.clone() else {
            let error = DesktopError::RunTriggerUnavailable;
            self.review.run = Some(RunNotice::Error {
                kind,
                message: error.to_string(),
            });
            self.report_error(&error);
            return Err(error);
        };
        match trigger.trigger(kind, section.id) {
            Ok(run) => {
                self.active_run = Some(run.id);
                self.review.run = Some(RunNotice::Running {
                    kind,
                    section: section.name.clone(),
                    run_id: run.id,
                });
                self.review.notice = None;
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.review.run = Some(RunNotice::Error {
                    kind,
                    message: error.to_string(),
                });
                let error = DesktopError::RunTrigger(error);
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a trigger performed by a background task.
    pub fn apply_trigger_result(
        &mut self,
        kind: RunKind,
        section: &Section,
        result: Result<Run, RunTriggerError>,
    ) {
        match result {
            Ok(run) => {
                self.active_run = Some(run.id);
                self.review.run = Some(RunNotice::Running {
                    kind,
                    section: section.name.clone(),
                    run_id: run.id,
                });
                self.review.notice = None;
                self.error = None;
            }
            Err(error) => {
                self.review.run = Some(RunNotice::Error {
                    kind,
                    message: error.to_string(),
                });
                self.report_error(&DesktopError::RunTrigger(error));
            }
        }
    }

    /// Apply the newest state of the active run.
    ///
    /// Returns [`RunUpdate::Stale`] when a newer run replaced this one, so the
    /// native poll loop can stop and refresh instead of overwriting the notice.
    pub fn apply_run_update(&mut self, run: &Run) -> RunUpdate {
        if self.active_run != Some(run.id) {
            return RunUpdate::Stale;
        }
        let section = self
            .sections
            .iter()
            .find(|candidate| candidate.id == run.section_id)
            .map_or_else(
                || "Unknown section".to_owned(),
                |section| section.name.clone(),
            );
        let log = run
            .log_excerpt
            .as_deref()
            .map(|log| self.redact_run_log(log));
        self.review.run = Some(match run.status {
            RunStatus::Running => RunNotice::Running {
                kind: run.kind,
                section,
                run_id: run.id,
            },
            RunStatus::Finished => RunNotice::Finished {
                kind: run.kind,
                section,
                run_id: run.id,
                proposals: run.proposal_count,
                log,
            },
            RunStatus::Failed => RunNotice::Failed {
                kind: run.kind,
                section,
                run_id: run.id,
                log,
            },
        });
        if run.status == RunStatus::Running {
            RunUpdate::Running
        } else {
            self.active_run = None;
            RunUpdate::Terminal
        }
    }

    /// Mark a still-running notice as failed once its poll deadline expires.
    ///
    /// Only the run whose id is still displayed is affected, so a timer that
    /// fired for an older run cannot fail a newer one's notice.
    pub fn expire_run_notice(&mut self, run_id: RunId) {
        let Some(RunNotice::Running {
            kind,
            section,
            run_id: notice_id,
        }) = self.review.run.as_ref()
        else {
            return;
        };
        if *notice_id != run_id {
            return;
        }
        let kind = *kind;
        let section = section.clone();
        self.active_run = None;
        self.review.run = Some(RunNotice::Failed {
            kind,
            section,
            run_id,
            log: Some("run status polling timed out".to_owned()),
        });
    }

    /// Clear a running notice when a poll cannot read its run.
    ///
    /// A missing row, a read failure, or a run replaced by a newer trigger must
    /// not leave a stale "running" banner forever.
    pub fn abandon_run_notice(&mut self, run_id: RunId) {
        let Some(RunNotice::Running {
            run_id: notice_id, ..
        }) = self.review.run.as_ref()
        else {
            return;
        };
        if *notice_id != run_id {
            return;
        }
        self.active_run = None;
        self.review.run = None;
    }

    /// Poll the active run once and update the notice.
    ///
    /// A poll that cannot read the run clears the running notice instead of
    /// leaving it stuck.
    ///
    /// # Errors
    ///
    /// Returns an error if the run row cannot be read.
    pub fn refresh_run_notice(&mut self, service: &DesktopService) -> Result<(), DesktopError> {
        let Some(id) = self.active_run else {
            return Ok(());
        };
        match service.run(id) {
            Ok(Some(run)) => {
                self.apply_run_update(&run);
                Ok(())
            }
            Ok(None) => {
                self.abandon_run_notice(id);
                Ok(())
            }
            Err(error) => {
                self.abandon_run_notice(id);
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Start a refresh run for the selected/first section.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Controller::trigger_run`].
    pub fn trigger_refresh(&mut self) -> Result<(), DesktopError> {
        self.trigger_selected_section(RunKind::Refresh)
    }

    /// Start an audit run for the selected/first section.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Controller::trigger_run`].
    pub fn trigger_audit(&mut self) -> Result<(), DesktopError> {
        self.trigger_selected_section(RunKind::Audit)
    }

    pub(super) fn trigger_selected_section(&mut self, kind: RunKind) -> Result<(), DesktopError> {
        let Some(section) = self.review_section() else {
            let error = DesktopError::NoSection;
            self.review.run = Some(RunNotice::Error {
                kind,
                message: error.to_string(),
            });
            self.report_error(&error);
            return Err(error);
        };
        self.trigger_run(kind, &section)
    }

    pub(super) fn review_key(&mut self, key: &str, repeat: bool) -> KeyAction {
        let normalized = normalized_key(key).to_ascii_lowercase();
        if repeat && matches!(normalized.as_str(), "a" | "r" | "d") {
            return KeyAction::None;
        }
        match normalized.as_str() {
            "j" | "down" => {
                self.select_review_next();
                KeyAction::None
            }
            "k" | "up" => {
                self.select_review_prev();
                KeyAction::None
            }
            "tab" => {
                self.toggle_review_tab();
                KeyAction::None
            }
            "1" => {
                self.set_review_tab(ReviewTab::Suggestions);
                KeyAction::None
            }
            "2" => {
                self.set_review_tab(ReviewTab::Verdicts);
                KeyAction::None
            }
            "a" => KeyAction::ReviewAccept,
            "r" => KeyAction::ReviewReject,
            "d" => KeyAction::ReviewConfirmDelete,
            "escape" => {
                if self.review.confirm_delete {
                    self.clear_delete_confirmation();
                    self.review.notice = None;
                } else {
                    self.set_view(View::Bench);
                }
                KeyAction::None
            }
            _ => KeyAction::None,
        }
    }

    pub(super) fn arm_delete_confirmation(
        &mut self,
        id: lestuds_store::VerdictId,
        action: VerdictAction,
    ) {
        self.review.confirm_delete = true;
        self.review.confirm_delete_for = Some(id);
        self.review.notice_confirmed = false;
        self.review.notice = Some(
            if action == VerdictAction::Archive {
                "Press a or click Confirm archive again to archive."
            } else {
                "Press a or click Confirm delete again to delete."
            }
            .to_owned(),
        );
    }

    pub(super) const fn clear_delete_confirmation(&mut self) {
        self.review.confirm_delete = false;
        self.review.confirm_delete_for = None;
    }

    pub(super) fn clear_stale_delete_confirmation(&mut self) {
        let Some(id) = self.review.confirm_delete_for else {
            self.clear_delete_confirmation();
            return;
        };
        if self.review.selected_verdict != Some(id) || !self.review_verdict_ids().contains(&id) {
            self.clear_delete_confirmation();
        }
    }

    pub(super) fn redact_run_log(&self, log: &str) -> String {
        self.run_trigger
            .as_ref()
            .map_or_else(|| log.to_owned(), |trigger| trigger.redact(log))
    }

    pub(super) fn review_filter_allows(&self, section: SectionId) -> bool {
        self.review
            .section_filter
            .is_none_or(|filter| filter == section)
    }

    pub(super) fn review_suggestion_ids(&self) -> Vec<lestuds_store::SuggestionId> {
        self.review
            .queue
            .suggestions
            .iter()
            .filter(|row| self.review_filter_allows(row.suggestion.section_id))
            .map(|row| row.suggestion.id)
            .collect()
    }

    pub(super) fn review_verdict_ids(&self) -> Vec<lestuds_store::VerdictId> {
        self.review
            .queue
            .verdicts
            .iter()
            .filter(|row| {
                row.section_id
                    .is_none_or(|section| self.review_filter_allows(section))
            })
            .map(|row| row.verdict.id)
            .collect()
    }

    pub(super) fn ensure_review_filter(&mut self) {
        if self
            .review
            .section_filter
            .is_some_and(|id| !self.sections.iter().any(|section| section.id == id))
        {
            self.review.section_filter = None;
        }
    }

    pub(super) fn ensure_review_selections(&mut self) {
        match self.review.tab {
            ReviewTab::Suggestions => {
                let ids = self.review_suggestion_ids();
                if !self
                    .review
                    .selected_suggestion
                    .is_some_and(|id| ids.contains(&id))
                {
                    self.review.selected_suggestion = ids.first().copied();
                }
            }
            ReviewTab::Verdicts => {
                let ids = self.review_verdict_ids();
                if !self
                    .review
                    .selected_verdict
                    .is_some_and(|id| ids.contains(&id))
                {
                    self.review.selected_verdict = ids.first().copied();
                }
            }
        }
    }

    pub(super) fn decision_index(&self, decision: ReviewDecision) -> Option<usize> {
        match decision {
            ReviewDecision::AcceptSuggestion(id) | ReviewDecision::RejectSuggestion(id) => self
                .review_suggestion_ids()
                .iter()
                .position(|candidate| *candidate == id),
            ReviewDecision::AcceptVerdict { id, .. } | ReviewDecision::DismissVerdict(id) => self
                .review_verdict_ids()
                .iter()
                .position(|candidate| *candidate == id),
        }
    }

    pub(super) fn select_review_successor(&mut self, suggestions: bool, old_index: Option<usize>) {
        if suggestions {
            let ids = self.review_suggestion_ids();
            let successor = old_index
                .and_then(|index| ids.get(index).or_else(|| ids.last()))
                .copied();
            self.review.selected_suggestion = successor.or_else(|| ids.first().copied());
        } else {
            let ids = self.review_verdict_ids();
            let successor = old_index
                .and_then(|index| ids.get(index).or_else(|| ids.last()))
                .copied();
            self.review.selected_verdict = successor.or_else(|| ids.first().copied());
        }
    }
}
