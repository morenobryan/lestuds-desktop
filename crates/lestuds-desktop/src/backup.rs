//! GPUI-free backup state and daily check.
//!
//! [`BackupService`] is the only UI-side entry point to the store's backup
//! module. It reads the newest backup and retention for Settings, runs the daily
//! check once per local day, and takes manual backups. Every method is
//! synchronous and must run on the background executor; the render thread only
//! applies the resulting [`BackupState`].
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

/// The Backup card's state, independent of GPUI.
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
    /// The label for the newest backup.
    ///
    /// A date-only name shows only the date; only a `-HHMMSS` name shows a real
    /// time. The midnight value encoded in a date-only name is not a real time.
    #[must_use]
    pub fn last_backup_label(&self) -> String {
        self.last_backup.as_ref().map_or_else(
            || "No backup yet".to_owned(),
            |backup| {
                let date = backup.created_at.date();
                let time = backup.created_at.time();
                if backup.has_time {
                    format!(
                        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                        date.year(),
                        u8::from(date.month()),
                        date.day(),
                        time.hour(),
                        time.minute(),
                        time.second()
                    )
                } else {
                    format!(
                        "{:04}-{:02}-{:02}",
                        date.year(),
                        u8::from(date.month()),
                        date.day()
                    )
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
    /// The running flag and any existing error/warning stay as the card shows
    /// them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the backup directory cannot be read.
    pub fn refresh_state(&self, state: &mut BackupState) -> Result<(), StoreError> {
        let snapshot = self.snapshot()?;
        state.last_backup = snapshot.last_backup;
        state.retention = snapshot.retention;
        Ok(())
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
