//! Blocking work the reducer hands to the worker pool.

use tokio::runtime::Runtime;

use super::event::Done;

/// What a job does, so tests and logs can name it without running it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobLabel {
    Refresh,
    Capture,
    AddPreview,
    Extract,
    Triage,
    TriageMany,
    SetFocus,
    Lane,
    Move,
    Retag,
    Estimate,
    Open,
    OpenDetail,
    DetailWrite,
    DetailMarkConsumed,
    OpenExternal,
    Search,
    SearchOpen,
    Complete,
    Snooze,
    Delete,
    Undo,
    CloseReader,
    SaveProgress,
    Settings,
    SectionCommand,
    ReaderPersist,
    CopyToken,
    ReviewDecision,
    ReviewTrigger,
    RunPoll,
    CalendarPrefill,
    CalendarOptIn,
    CalendarSave,
    BenchGuide,
    BackupDaily,
    BackupDue,
    BackupCheck,
    BackupNow,
    BackupSnapshot,
    PairingApprove,
}

impl JobLabel {
    /// Whether the job can hold a worker for a long time: network fetches, section commands,
    /// helper processes (the calendar) and backups. These run on their own small pool so the
    /// jobs a keypress waits on (open, complete, snooze, triage, save progress, refresh)
    /// never queue behind them.
    #[must_use]
    pub const fn is_slow(self) -> bool {
        matches!(
            self,
            Self::Extract
                | Self::AddPreview
                | Self::SectionCommand
                | Self::ReviewTrigger
                | Self::CalendarPrefill
                | Self::CalendarOptIn
                | Self::BackupDaily
                | Self::BackupDue
                | Self::BackupCheck
                | Self::BackupNow
                | Self::BackupSnapshot
        )
    }
}

type Blocking = Box<dyn FnOnce() -> Done + Send>;
type WithRuntime = Box<dyn FnOnce(&Runtime) -> Done + Send>;

enum Body {
    Blocking(Blocking),
    WithRuntime(WithRuntime),
}

/// One unit of blocking work and the closure that applies its result.
pub struct Job {
    /// What the job does.
    pub label: JobLabel,
    body: Body,
}

impl Job {
    /// A job that needs no async runtime.
    pub fn new(label: JobLabel, run: impl FnOnce() -> Done + Send + 'static) -> Self {
        Self {
            label,
            body: Body::Blocking(Box::new(run)),
        }
    }

    /// A job that `block_on`s async services on the runtime it is given.
    pub fn with_runtime(
        label: JobLabel,
        run: impl FnOnce(&Runtime) -> Done + Send + 'static,
    ) -> Self {
        Self {
            label,
            body: Body::WithRuntime(Box::new(run)),
        }
    }

    /// Whether the job needs an async runtime; a worker builds its own only for such a job.
    #[must_use]
    pub const fn needs_runtime(&self) -> bool {
        matches!(self.body, Body::WithRuntime(_))
    }

    /// Run on a worker that owns `runtime`.
    #[must_use]
    pub fn run_in(self, runtime: &Runtime) -> Done {
        match self.body {
            Body::Blocking(run) => run(),
            Body::WithRuntime(run) => run(runtime),
        }
    }

    /// Run on the calling thread, building a throwaway runtime when one is needed.
    ///
    /// A runtime the OS refuses to build drops the result, which only happens
    /// when the process is out of threads or file descriptors.
    #[must_use]
    pub fn run(self) -> Done {
        let label = self.label;
        match self.body {
            Body::Blocking(run) => run(),
            Body::WithRuntime(run) => tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_or_else(|_| Done::lost(label), |runtime| run(&runtime)),
        }
    }
}
