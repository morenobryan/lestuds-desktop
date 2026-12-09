//! Banner bookkeeping: confirmations that clear themselves, dismissing, and the
//! one-step undo for Done, Snooze, File and Delete.
//!
//! Undo is deliberately narrow. It covers only the most recent action and is dropped
//! as soon as any other write is queued, when its confirmation clears, or when the
//! store reports the item changed underneath it.

use time::OffsetDateTime;

use super::command::BannerKind;
use super::{AppState, Done, Job, JobLabel, Output, Timer};
use crate::background::{self, UndoAction};
use crate::service::{DesktopError, DesktopService};

/// How long a confirmation stays before it clears itself.
const NOTICE_LIFETIME: std::time::Duration = std::time::Duration::from_secs(6);

/// The copy shown with an offered undo.
const UNDO_LABEL: &str = "Undo ⌘Z";
/// Shown when the store refuses an undo because the item moved on.
const UNDO_STALE: &str = "Couldn't undo: that item changed since.";

/// The one undoable action and the confirmation that offers it.
#[derive(Debug, Clone)]
pub(super) struct UndoEntry {
    action: UndoAction,
    /// The notice text the offer is attached to.
    notice: String,
}

impl UndoAction {
    fn done_notice(&self) -> String {
        match self {
            Self::Complete { .. } => "Marked done".to_owned(),
            Self::Snooze { .. } => "Snoozed for a day".to_owned(),
            Self::Delete { .. } => "Deleted".to_owned(),
            Self::File { lane, filed } if filed.len() > 1 => {
                format!("Filed {} to {lane}", filed.len())
            }
            Self::File { lane, .. } => format!("Filed to {lane}"),
        }
    }

    fn undone_notice(&self, restored: usize) -> String {
        match self {
            Self::Complete { .. } => "Put back on your Bench".to_owned(),
            Self::Snooze { .. } => "Snooze cancelled".to_owned(),
            Self::Delete { .. } => "Restored".to_owned(),
            Self::File { filed, .. } if restored < filed.len() => {
                format!("{restored} of {} back in your Inbox", filed.len())
            }
            Self::File { .. } => "Back in your Inbox".to_owned(),
        }
    }
}

/// Job labels that write to the item store. Queuing one retires a pending undo.
const fn is_write(label: JobLabel) -> bool {
    matches!(
        label,
        JobLabel::Capture
            | JobLabel::Triage
            | JobLabel::TriageMany
            | JobLabel::SetFocus
            | JobLabel::Move
            | JobLabel::Retag
            | JobLabel::Estimate
            | JobLabel::Open
            | JobLabel::OpenDetail
            | JobLabel::DetailWrite
            | JobLabel::DetailMarkConsumed
            | JobLabel::Complete
            | JobLabel::Snooze
            | JobLabel::Delete
            | JobLabel::ReviewDecision
            | JobLabel::CloseReader
    )
}

impl AppState {
    /// After every event: retire a stale undo and arm the confirmation timer.
    pub(super) fn after_event(&mut self, output: &mut Output) {
        // A delete confirmation belongs to the item in front of the user.
        if !self.delete_arm_is_current() {
            self.delete_arm = None;
            output.changed = true;
        }
        if output.jobs.iter().any(|job| is_write(job.label)) {
            self.undo = None;
        }
        if self
            .undo
            .as_ref()
            .is_some_and(|undo| self.controller.notice() != Some(undo.notice.as_str()))
        {
            // The offer's confirmation was replaced or cleared: it is no longer
            // visible, so it must not stay armed for a later ⌘Z.
            self.undo = None;
        }
        let current = self.controller.notice().map(str::to_owned);
        if current != self.notice_seen || self.notice_rearm {
            self.notice_rearm = false;
            self.notice_seen = current;
            self.notice_revision = self.notice_revision.wrapping_add(1);
            output.changed = true;
            if self.controller.notice_is_transient() {
                output.timers.push(Timer {
                    after: NOTICE_LIFETIME,
                    tick: super::Tick::NoticeExpire {
                        revision: self.notice_revision,
                    },
                });
            }
        }
    }

    /// Restart the confirmation timer even though the text did not change.
    pub(super) const fn rearm_notice(&mut self) {
        self.notice_rearm = true;
    }

    /// The timer for the visible confirmation fired.
    pub(super) fn notice_expired(&mut self, revision: u64) -> Output {
        if revision != self.notice_revision || !self.controller.notice_is_transient() {
            return Output::default();
        }
        self.clear_notice_and_undo();
        Output::changed()
    }

    fn clear_notice_and_undo(&mut self) {
        self.controller.clear_notice();
        self.undo = None;
    }

    /// The close button on a banner.
    pub(super) fn dismiss_banner(&mut self, kind: BannerKind) -> Output {
        match kind {
            BannerKind::Api => return Output::default(),
            BannerKind::Error => self.controller.clear_error(),
            BannerKind::Notice => self.clear_notice_and_undo(),
        }
        Output::changed()
    }

    /// The action label for the notice banner, while its undo is still on offer.
    pub(super) fn notice_action_label(&self) -> Option<String> {
        let undo = self.undo.as_ref()?;
        (self.controller.notice() == Some(undo.notice.as_str())).then(|| UNDO_LABEL.to_owned())
    }

    /// Offer an undo for an action that just committed.
    pub(super) fn offer_undo(&mut self, action: Option<UndoAction>) {
        let Some(action) = action else {
            return;
        };
        let notice = action.done_notice();
        self.controller.set_sticky_notice(&notice);
        self.undo = Some(UndoEntry { action, notice });
        self.rearm_notice();
    }

    /// ⌘Z or the banner's Undo button.
    pub(super) fn undo_last(&mut self, now: OffsetDateTime) -> Output {
        let Some(entry) = self.undo.take() else {
            return Output::default();
        };
        if self.controller.notice() != Some(entry.notice.as_str()) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let action = entry.action;
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Undo, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| background::undo(&service, &action, &moment, now))
                .map(|(refresh, restored)| (refresh, action.undone_notice(restored)));
            Done::new(JobLabel::Undo, move |state, _| {
                match result {
                    Ok((refresh, notice)) => {
                        if state.controller.apply_undo_commit(generation, refresh) {
                            // A partial undo ("1 of 2 back…") is a warning, not a success.
                            if notice.contains(" of ") {
                                state.controller.set_transient_notice(&notice);
                            } else {
                                state.controller.set_transient_confirmation(&notice);
                            }
                            state.rearm_notice();
                        }
                    }
                    Err(DesktopError::Store(lestuds_store::StoreError::UndoUnavailable)) => {
                        state.controller.set_transient_notice(UNDO_STALE);
                        state.rearm_notice();
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                Output::changed()
            })
        }));
        output
    }
}
