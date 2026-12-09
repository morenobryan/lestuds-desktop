//! What the reducer consumes: commands, finished jobs and timer ticks.

use lestuds_store::RunId;
use time::OffsetDateTime;

use super::command::Command;
use super::job::JobLabel;
use super::{AppState, Output};

/// One input to [`AppState::handle`].
pub enum Event {
    /// A user intent from the front end.
    Command(Command),
    /// A worker finished a job.
    Done(Done),
    /// A timer fired.
    Tick(Tick),
}

/// A timer the reducer asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    /// Drain the change and pairing inboxes and re-read the API status. Sent by the
    /// forwarding threads when something arrives, never by a timer.
    ChangePoll,
    /// Look for a newly due daily backup.
    BackupProbe,
    /// The search query has been quiet long enough to run.
    SearchDebounce {
        /// The palette revision the timer was armed for.
        revision: u64,
    },
    /// A confirmation has been visible long enough to clear.
    NoticeExpire {
        /// The notice revision the timer was armed for.
        revision: u64,
    },
    /// The reader scroll position has been quiet long enough to persist.
    ScrollTick {
        /// The scroll generation the timer was armed for.
        generation: u64,
    },
    /// The Add sheet's link has been quiet long enough to read the page.
    AddPreview {
        /// The link revision the timer was armed for.
        revision: u64,
    },
    /// Poll one running section command.
    RunPoll {
        /// The run being watched.
        run_id: RunId,
        /// When polling began, for the deadline.
        started: OffsetDateTime,
    },
}

type Apply = Box<dyn FnOnce(&mut AppState, OffsetDateTime) -> Output + Send>;

/// A finished job: the worker computed the result, `apply` records it on the core thread.
pub struct Done {
    /// The job this answers.
    pub label: JobLabel,
    apply: Apply,
}

impl Done {
    /// Wrap the application of a worker's result.
    pub fn new(
        label: JobLabel,
        apply: impl FnOnce(&mut AppState, OffsetDateTime) -> Output + Send + 'static,
    ) -> Self {
        Self {
            label,
            apply: Box::new(apply),
        }
    }

    /// A job whose worker could not run it; applying it changes nothing.
    #[must_use]
    pub fn lost(label: JobLabel) -> Self {
        Self::new(label, |_, _| Output::default())
    }

    /// A job that panicked on its worker: release whatever state was waiting on it.
    #[must_use]
    pub fn panicked(label: JobLabel) -> Self {
        Self::new(label, move |state, _| state.job_panicked(label))
    }

    pub(crate) fn apply(self, state: &mut AppState, now: OffsetDateTime) -> Output {
        (self.apply)(state, now)
    }
}

impl AppState {
    /// Record that a job panicked, so UI state it owned is not stuck "running".
    fn job_panicked(&mut self, label: JobLabel) -> Output {
        match label {
            JobLabel::BackupDaily | JobLabel::BackupDue | JobLabel::BackupNow => {
                self.backup_ui
                    .apply_failure("the backup stopped unexpectedly");
            }
            _ => {}
        }
        Output::changed()
    }
}
