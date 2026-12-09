//! UI-free backup state and daily check.
//!
//! [`BackupService`] is the only UI-side entry point to the store's backup
//! module. It reads the newest backup and retention for Settings, runs the daily
//! check on app start and once a minute while the app is running, and takes
//! manual backups. Opening Settings only reloads the listing; the timer remains
//! the single daily path. Every IO method is synchronous and must run on the
//! background executor; the render thread only applies the resulting
//! [`BackupState`]. The `running` flag guards every automatic check so a probe
//! cannot overlap a manual backup, and a listing refresh never replaces state a
//! run already owns.
//!
//! The clock is injected through [`BackupClock`]. Production uses
//! [`SystemBackupClock`], which supplies the local UTC offset so a backup at
//! 23:30 in UTC-05:00 is named for 1 December rather than the next UTC day.
//! Tests inject a fixed offset to cross the UTC boundary deterministically.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lestuds_store::{paths, BackupInfo, BackupRun, Store, StoreError, DEFAULT_BACKUP_RETENTION};
use time::OffsetDateTime;

/// A source of the current time used for backup names and the daily check.
pub trait BackupClock: Send + Sync {
    /// The current instant, preferably carrying the local UTC offset.
    fn now(&self) -> OffsetDateTime;
}

/// The production clock: local time, falling back to UTC when unavailable.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemBackupClock;

impl BackupClock for SystemBackupClock {
    fn now(&self) -> OffsetDateTime {
        lestuds_store::local_now()
    }
}

const fn month_abbreviation(month: time::Month) -> &'static str {
    match month {
        time::Month::January => "Jan",
        time::Month::February => "Feb",
        time::Month::March => "Mar",
        time::Month::April => "Apr",
        time::Month::May => "May",
        time::Month::June => "Jun",
        time::Month::July => "Jul",
        time::Month::August => "Aug",
        time::Month::September => "Sep",
        time::Month::October => "Oct",
        time::Month::November => "Nov",
        time::Month::December => "Dec",
    }
}

/// The Backup card's state, independent of any UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupState {
    /// The newest backup file, if the directory holds one.
    pub last_backup: Option<BackupInfo>,
    /// How many matching backups retention keeps.
    pub retention: usize,
    /// Whether a backup is currently running.
    pub running: bool,
    /// The newest non-blocking failure, shown without hiding the last backup.
    pub error: Option<String>,
    /// A successful backup whose retention prune failed.
    ///
    /// The backup path is still valid; this is a warning, not an error.
    pub warning: Option<String>,
}

impl Default for BackupState {
    fn default() -> Self {
        Self {
            last_backup: None,
            retention: DEFAULT_BACKUP_RETENTION,
            running: false,
            error: None,
            warning: None,
        }
    }
}

impl BackupState {
    /// The friendly label for the newest backup, read at `now`.
    ///
    /// `Today`, `Yesterday` or a short date (`5 Dec`, with the year when it is
    /// not this one). A date-only name shows no time; only a `-HHMMSS` name adds
    /// `at 09:15`, because the midnight value encoded in a date-only name is not
    /// a real time. Days are compared on the calendar, never as elapsed hours.
    #[must_use]
    pub fn last_backup_label(&self, now: OffsetDateTime) -> String {
        self.last_backup.as_ref().map_or_else(
            || "No backup yet".to_owned(),
            |backup| {
                let date = backup.created_at.date();
                let today = now.date();
                let day = if date == today {
                    "Today".to_owned()
                } else if today.previous_day() == Some(date) {
                    "Yesterday".to_owned()
                } else if date.year() == today.year() {
                    format!("{} {}", date.day(), month_abbreviation(date.month()))
                } else {
                    format!(
                        "{} {} {}",
                        date.day(),
                        month_abbreviation(date.month()),
                        date.year()
                    )
                };
                if backup.has_time {
                    let time = backup.created_at.time();
                    format!("{day} at {:02}:{:02}", time.hour(), time.minute())
                } else {
                    day
                }
            },
        )
    }

    /// Mark a backup as started without discarding the last successful backup.
    pub fn apply_started(&mut self) {
        self.running = true;
        self.error = None;
        self.warning = None;
    }

    /// Apply a successful backup and any non-fatal prune warning.
    pub fn apply_run(&mut self, run: &BackupRun) {
        self.last_backup = Some(run.backup.clone());
        self.running = false;
        self.error = None;
        self.warning = run.warning.as_ref().map(ToString::to_string);
    }

    /// Apply a failure without blocking later reads or attempts.
    pub fn apply_failure(&mut self, message: impl Into<String>) {
        self.running = false;
        self.error = Some(message.into());
        self.warning = None;
    }

    /// Merge a refreshed listing, never disturbing an in-flight run.
    ///
    /// A refresh only owns `last_backup` and `retention`. While `running` is
    /// set, that entry belongs to the run that is about to finish, so a listing
    /// taken before it completes must not replace it. Returns whether the
    /// snapshot was applied.
    pub fn apply_refresh(&mut self, snapshot: &Self) -> bool {
        if self.running {
            return false;
        }
        self.last_backup.clone_from(&snapshot.last_backup);
        self.retention = snapshot.retention;
        true
    }

    /// Record a refresh read failure without disturbing an in-flight run.
    pub fn apply_refresh_failure(&mut self, message: impl Into<String>) {
        if self.running {
            return;
        }
        self.error = Some(message.into());
    }

    /// Claim the daily slot when `due` is true and no run is active.
    ///
    /// The due read itself belongs on the background executor; this applies its
    /// decision on the render thread and marks the card running before the
    /// blocking backup starts. Returns `false` when a run already owns the card
    /// or the day needs no backup.
    pub fn claim_due(&mut self, due: bool) -> bool {
        if !due || self.running {
            return false;
        }
        self.apply_started();
        true
    }

    /// Apply the result of a run claimed by [`BackupState::claim_due`].
    ///
    /// Only the fields the run owns change; a refresh that landed meanwhile is
    /// ignored by [`BackupState::apply_refresh`] while `running` is set.
    pub fn finish_due(&mut self, result: &Result<Option<BackupRun>, StoreError>) {
        match result {
            Ok(Some(run)) => self.apply_run(run),
            Ok(None) => self.running = false,
            Err(error) => self.apply_failure(error.to_string()),
        }
    }
}

/// Reads backup state and performs backups for one lestuds home.
pub struct BackupService {
    home: PathBuf,
    store: Arc<Store>,
    clock: Arc<dyn BackupClock>,
    retention: usize,
}

impl BackupService {
    /// Create a service over the store already opened by the desktop.
    #[must_use]
    pub fn new(home: PathBuf, store: Arc<Store>, clock: Arc<dyn BackupClock>) -> Self {
        Self {
            home,
            store,
            clock,
            retention: DEFAULT_BACKUP_RETENTION,
        }
    }

    /// The directory holding this home's backups.
    #[must_use]
    pub fn backup_dir(&self) -> PathBuf {
        paths::backups_dir(&self.home)
    }

    /// Read the newest backup and the retention limit for the Settings card.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the backup directory cannot be read.
    pub fn snapshot(&self) -> Result<BackupState, StoreError> {
        let mut backups = self.store.list_backups(&self.backup_dir())?;
        Ok(BackupState {
            last_backup: backups.pop(),
            retention: self.retention,
            running: false,
            error: None,
            warning: None,
        })
    }

    /// Reload the newest backup without disturbing an in-flight run.
    ///
    /// Settings calls this when it opens so a backup taken by the CLI (or a day
    /// that rolled over while the window was elsewhere) appears immediately.
    /// The `running` check happens before the directory read: while a run owns
    /// the card there is nothing to reload, and skipping the IO avoids racing
    /// the result that is about to land.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the backup directory cannot be read.
    pub fn refresh_state(&self, state: &mut BackupState) -> Result<(), StoreError> {
        if state.running {
            return Ok(());
        }
        let snapshot = self.snapshot()?;
        // The render thread may have started a run between the background read
        // and this apply; `apply_refresh` re-checks and refuses to clobber it.
        state.apply_refresh(&snapshot);
        Ok(())
    }

    /// Whether a backup is due for the service clock's local day.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the backup directory cannot be read.
    pub fn backup_due(&self) -> Result<bool, StoreError> {
        self.store.backup_due(&self.backup_dir(), self.clock.now())
    }

    /// Run one complete due→backup→apply cycle for the daily timer.
    ///
    /// This is the synchronous composition used by tests and any caller already
    /// on a background thread. It checks the running guard and the local day,
    /// marks the card running through [`BackupState::claim_due`], takes the
    /// backup, then merges the result with [`BackupState::finish_due`]. The
    /// desktop timer splits the same two state transitions around the blocking
    /// backup so the running flag is visible on the render thread first.
    ///
    /// Returns `Ok(None)` when a run already owns the card or today already has
    /// a backup.
    ///
    /// # Errors
    ///
    /// Returns and records the store error when the backup or verification
    /// fails.
    pub fn run_due(&self, state: &mut BackupState) -> Result<Option<BackupRun>, StoreError> {
        if !state.claim_due(self.backup_due()?) {
            return Ok(None);
        }
        let result = self.daily_check();
        state.finish_due(&result);
        result
    }

    /// Take one backup when this local day has none, then prune.
    ///
    /// The check is idempotent per local day. Stale temporary copies are swept
    /// even when no backup is due; a sweep failure never blocks the backup.
    ///
    /// # Errors
    ///
    /// Returns the store error when the backup or its verification fails.
    pub fn daily_check(&self) -> Result<Option<BackupRun>, StoreError> {
        let dir = self.backup_dir();
        let now = self.clock.now();
        // File mtimes are wall-clock values. An injected (or clock-skewed) time
        // must drive naming/due checks only, never age a live temporary file.
        let _ = self
            .store
            .sweep_stale_backup_temps(&dir, OffsetDateTime::now_utc());
        if !self.store.backup_due(&dir, now)? {
            return Ok(None);
        }
        self.backup_at(&dir, now).map(Some)
    }

    /// Take a manual backup now, then prune to the retention limit.
    ///
    /// A prune failure is carried as a warning in the returned [`BackupRun`];
    /// the backup itself is already complete.
    ///
    /// # Errors
    ///
    /// Returns the store error when the backup or its verification fails.
    pub fn backup_now(&self) -> Result<BackupRun, StoreError> {
        let dir = self.backup_dir();
        let now = self.clock.now();
        self.backup_at(&dir, now)
    }

    fn backup_at(&self, dir: &Path, now: OffsetDateTime) -> Result<BackupRun, StoreError> {
        self.store.backup_and_prune(dir, now, self.retention)
    }
}
