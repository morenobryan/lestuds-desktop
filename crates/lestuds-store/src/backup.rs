//! Verified SQLite backups and filename-based retention.

#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time};

use crate::error::StoreError;
use crate::{lock, user_version, Store};

/// Number of newest backups kept by default.
pub const DEFAULT_BACKUP_RETENTION: usize = 14;

/// Prefix shared by every backup database file.
const BACKUP_PREFIX: &str = "lestuds-";

/// Suffix shared by every backup database file.
const BACKUP_SUFFIX: &str = ".db";

/// Prefix shared by temporary copies while `VACUUM INTO` is running.
const TEMP_PREFIX: &str = ".lestuds-backup-";

/// Suffix shared by temporary copies while `VACUUM INTO` is running.
const TEMP_SUFFIX: &str = ".tmp";

/// Separates the date and the optional same-day time suffix.
const TIME_SEPARATOR: char = '-';

/// Width of the `YYYY-MM-DD` portion of a backup name.
const DATE_WIDTH: usize = 10;

/// Width of the `HHMMSS` same-day suffix.
const TIME_WIDTH: usize = 6;

/// Distinguishes temporary files created by concurrent backups in one process.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// The current local time, falling back to UTC when the platform does not
/// report a local offset.
///
/// Backup names encode a calendar date, so callers that name or compare them
/// should pass a time that carries the user's local offset. Falling back to UTC
/// keeps the day boundary consistent with the names even when the offset cannot
/// be determined.
#[must_use]
pub fn local_now() -> OffsetDateTime {
    OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc())
}

/// Metadata for one stored backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    /// Absolute or caller-relative path to the backup database.
    pub path: PathBuf,
    /// When the backup was taken, or the date encoded in its name.
    pub created_at: OffsetDateTime,
    /// Size of the backup database in bytes.
    pub size_bytes: u64,
    /// Whether the name carries a real `HHMMSS` same-day suffix.
    ///
    /// A date-only name has no time of day; `created_at` is midnight only
    /// because that is the encoding, so callers must not display a time for it.
    pub has_time: bool,
}

impl Store {
    /// Take a verified backup of this store inside `dir`.
    ///
    /// The database is copied with `VACUUM INTO` through a temporary file in
    /// `dir`, so active WAL content is included and the copy is consistent. The
    /// copy is opened and its `PRAGMA user_version` compared with the store's
    /// before it is synced and published as `lestuds-YYYY-MM-DD.db`, or as
    /// `lestuds-YYYY-MM-DD-HHMMSS.db` when that date already has a backup.
    ///
    /// Publishing uses a hard link, which fails with `AlreadyExists` instead of
    /// overwriting, so two concurrent backups can never replace one another.
    /// The parent directory is synced after the link. `now` should carry the
    /// local offset; the date written into the name is `now.date()`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidBackupPath`] for an empty or traversing
    /// directory, [`StoreError::Io`] if the directory cannot be created or the
    /// copy cannot be published, [`StoreError::Sqlite`] if `VACUUM INTO` fails, or
    /// [`StoreError::BackupVerification`] if the copy's schema differs. A failed
    /// backup leaves no partial destination file.
    pub fn backup_now(&self, dir: &Path, now: OffsetDateTime) -> Result<BackupInfo, StoreError> {
        validate_backup_dir(dir)?;
        fs::create_dir_all(dir)?;
        // Best effort: a crashed process must not block this backup. File
        // modification times are wall-clock values, so use the wall clock here
        // rather than the caller-injected `now`.
        let _ = self.sweep_stale_backup_temps(dir, OffsetDateTime::now_utc());

        let temporary = temporary_path(dir)?;
        let result = self.write_backup(dir, &temporary, now);
        if result.is_err() {
            // Best effort only: the backup error is the actionable one.
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    /// List the backups in `dir`, oldest first.
    ///
    /// Only regular files whose complete name matches
    /// `lestuds-YYYY-MM-DD.db` or `lestuds-YYYY-MM-DD-HHMMSS.db` are returned.
    /// A missing directory is treated as empty. `created_at` is reconstructed
    /// from the name in UTC, because the name is the durable record.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the directory cannot be read or entry
    /// metadata cannot be fetched.
    pub fn list_backups(&self, dir: &Path) -> Result<Vec<BackupInfo>, StoreError> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };

        let mut backups = Vec::new();
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some((created_at, has_time)) = parse_backup_name(name) else {
                continue;
            };
            let metadata = entry.metadata()?;
            if !metadata.is_file() {
                continue;
            }
            backups.push(BackupInfo {
                path: entry.path(),
                created_at,
                size_bytes: metadata.len(),
                has_time,
            });
        }

        backups.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.path.cmp(&right.path))
        });
        Ok(backups)
    }

    /// Delete matching backups in `dir` beyond the newest `keep`.
    ///
    /// Only files recognised by [`Store::list_backups`] are considered;
    /// unrelated files and subdirectories are never touched.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the directory cannot be listed or a backup
    /// cannot be deleted.
    pub fn prune_backups(&self, dir: &Path, keep: usize) -> Result<usize, StoreError> {
        let backups = self.list_backups(dir)?;
        let remove_count = backups.len().saturating_sub(keep);
        let mut removed = 0;
        for backup in backups.iter().take(remove_count) {
            // A file can disappear between the listing and the deletion, for
            // example when two prunes overlap. That is already the outcome this
            // call wants, so it is not an error.
            if remove_file_if_present(&backup.path)? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Remove temporary backup copies older than one day.
    ///
    /// A process that crashes between `VACUUM INTO` and publishing leaves a
    /// `.lestuds-backup-*.tmp` file behind. [`Store::backup_now`] calls this
    /// before every backup; the desktop daily path calls it even when no backup
    /// is due. Files that are not regular temporary copies are ignored, as are
    /// temporary copies younger than `now - 1 day` (which may belong to a live
    /// backup in another thread).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the directory cannot be read or a stale
    /// temporary file cannot be removed. A missing directory is empty.
    pub fn sweep_stale_backup_temps(
        &self,
        dir: &Path,
        now: OffsetDateTime,
    ) -> Result<usize, StoreError> {
        let cutoff = now - Duration::days(1);
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error.into()),
        };

        let mut removed = 0;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !is_backup_temp(name) {
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if !metadata.is_file() {
                continue;
            }
            let Ok(modified) = metadata.modified() else {
                continue;
            };
            if OffsetDateTime::from(modified) < cutoff && remove_file_if_present(&entry.path())? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Report whether no backup exists for the local date of `now`.
    ///
    /// The date encoded in a backup's name is authoritative, so the check is
    /// idempotent per local day regardless of the time the backup ran. `now`
    /// keeps its own UTC offset: pass a local-offset time so `now.date()` is the
    /// user's calendar day. A UTC-shaped time would move the day boundary.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the backup directory cannot be read.
    pub fn backup_due(&self, dir: &Path, now: OffsetDateTime) -> Result<bool, StoreError> {
        let today = now.date();
        Ok(!self
            .list_backups(dir)?
            .iter()
            .any(|backup| backup.created_at.date() == today))
    }

    fn write_backup(
        &self,
        dir: &Path,
        temporary: &Path,
        now: OffsetDateTime,
    ) -> Result<BackupInfo, StoreError> {
        let expected_version = {
            let conn = lock(&self.writer);
            let version = user_version(&conn)?;
            let target = temporary.to_str().ok_or_else(|| {
                StoreError::InvalidBackupPath("backup path is not valid UTF-8".to_string())
            })?;
            conn.execute("VACUUM INTO ?1", [target])?;
            version
        };

        verify_backup_version(temporary, expected_version)?;

        OpenOptions::new().write(true).open(temporary)?.sync_all()?;

        let size_bytes = fs::metadata(temporary)?.len();
        let (destination, has_time) = publish_backup(dir, temporary, now)?;

        Ok(BackupInfo {
            path: destination,
            created_at: now,
            size_bytes,
            has_time,
        })
    }
}

fn validate_backup_dir(dir: &Path) -> Result<(), StoreError> {
    if dir.as_os_str().is_empty() {
        return Err(StoreError::InvalidBackupPath(
            "backup directory cannot be empty".to_string(),
        ));
    }
    if dir
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(StoreError::InvalidBackupPath(
            "backup directory cannot contain '..'".to_string(),
        ));
    }
    Ok(())
}

fn temporary_path(dir: &Path) -> Result<PathBuf, StoreError> {
    for _ in 0..100 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(
            "{TEMP_PREFIX}{}-{sequence}{TEMP_SUFFIX}",
            std::process::id()
        ));
        if !path.try_exists()? {
            return Ok(path);
        }
    }
    Err(StoreError::InvalidBackupPath(
        "could not allocate a temporary backup file".to_string(),
    ))
}

fn is_backup_temp(name: &str) -> bool {
    name.starts_with(TEMP_PREFIX) && name.ends_with(TEMP_SUFFIX)
}

fn backup_path(dir: &Path, now: OffsetDateTime, time: Option<Time>) -> PathBuf {
    let date = now.date();
    let stem = format!(
        "{BACKUP_PREFIX}{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    );
    time.map_or_else(
        || dir.join(format!("{stem}{BACKUP_SUFFIX}")),
        |time| {
            dir.join(format!(
                "{stem}{TIME_SEPARATOR}{:02}{:02}{:02}{BACKUP_SUFFIX}",
                time.hour(),
                time.minute(),
                time.second()
            ))
        },
    )
}

/// Publish `temporary` under the first free same-day name.
///
/// `hard_link` is the race-safe primitive: it creates the destination only when
/// that name does not already exist, so two backups that both see a free date
/// name cannot both succeed there and cannot rename over one another. The
/// parent directory is synced after the link, then the temporary name is
/// removed (best effort; a leftover is swept on a later backup).
fn publish_backup(
    dir: &Path,
    temporary: &Path,
    now: OffsetDateTime,
) -> Result<(PathBuf, bool), StoreError> {
    let date_path = backup_path(dir, now, None);
    if link_if_absent(temporary, &date_path)? {
        sync_directory(dir)?;
        let _ = fs::remove_file(temporary);
        return Ok((date_path, false));
    }

    let time_path = backup_path(dir, now, Some(now.time()));
    if link_if_absent(temporary, &time_path)? {
        sync_directory(dir)?;
        let _ = fs::remove_file(temporary);
        return Ok((time_path, true));
    }

    Err(StoreError::InvalidBackupPath(format!(
        "a backup already exists for this second: {}",
        time_path.display()
    )))
}

fn link_if_absent(existing: &Path, destination: &Path) -> Result<bool, StoreError> {
    match fs::hard_link(existing, destination) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn sync_directory(dir: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

fn remove_file_if_present(path: &Path) -> Result<bool, StoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn verify_backup_version(path: &Path, expected: i64) -> Result<(), StoreError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let actual: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if actual == expected {
        Ok(())
    } else {
        Err(StoreError::BackupVerification(format!(
            "schema version {actual} does not match the store's {expected}"
        )))
    }
}

fn parse_backup_name(name: &str) -> Option<(OffsetDateTime, bool)> {
    let stem = name
        .strip_prefix(BACKUP_PREFIX)?
        .strip_suffix(BACKUP_SUFFIX)?;
    let bytes = stem.as_bytes();

    let (date_text, time_text) = if bytes.len() == DATE_WIDTH {
        (stem, None)
    } else if bytes.len() == DATE_WIDTH + 1 + TIME_WIDTH {
        if bytes.get(DATE_WIDTH).copied()? != TIME_SEPARATOR as u8 {
            return None;
        }
        (
            stem.get(..DATE_WIDTH)?,
            Some(stem.get(DATE_WIDTH + 1..DATE_WIDTH + 1 + TIME_WIDTH)?),
        )
    } else {
        return None;
    };

    let date = parse_date(date_text)?;
    let (time, has_time) = match time_text {
        Some(text) => (parse_time(text)?, true),
        None => (Time::MIDNIGHT, false),
    };
    Some((PrimitiveDateTime::new(date, time).assume_utc(), has_time))
}

fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.split('-');
    let year = parse_number(parts.next()?, 4)?;
    let month = parse_number(parts.next()?, 2)?;
    let day = parse_number(parts.next()?, 2)?;
    if parts.next().is_some() {
        return None;
    }

    let year = i32::try_from(year).ok()?;
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    let day = u8::try_from(day).ok()?;
    Date::from_calendar_date(year, month, day).ok()
}

fn parse_time(text: &str) -> Option<Time> {
    if text.len() != TIME_WIDTH {
        return None;
    }
    let hour = parse_number(text.get(0..2)?, 2)?;
    let minute = parse_number(text.get(2..4)?, 2)?;
    let second = parse_number(text.get(4..6)?, 2)?;
    Time::from_hms(
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
        u8::try_from(second).ok()?,
    )
    .ok()
}

fn parse_number(text: &str, width: usize) -> Option<u32> {
    if text.len() != width || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use super::{link_if_absent, remove_file_if_present};

    #[test]
    fn removing_a_backup_that_already_vanished_is_not_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lestuds-2026-01-01.db");

        assert!(!remove_file_if_present(&path).expect("missing file is tolerated"));

        std::fs::write(&path, b"backup").expect("write backup");
        assert!(remove_file_if_present(&path).expect("present file is removed"));
        assert!(!path.try_exists().expect("stat removed file"));
    }

    #[test]
    fn only_one_thread_can_link_the_same_destination() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temporary = dir.path().join(".lestuds-backup-1-0.tmp");
        let destination = dir.path().join("lestuds-2026-01-01.db");
        std::fs::write(&temporary, b"backup").expect("write temporary");

        let barrier = Arc::new(Barrier::new(2));
        let linked = std::thread::scope(|scope| {
            let temporary = &temporary;
            let destination = &destination;
            let first_barrier = Arc::clone(&barrier);
            let second_barrier = Arc::clone(&barrier);
            let first = scope.spawn(move || {
                first_barrier.wait();
                link_if_absent(temporary, destination).expect("link")
            });
            let second = scope.spawn(move || {
                second_barrier.wait();
                link_if_absent(temporary, destination).expect("link")
            });
            [
                first.join().expect("first link thread"),
                second.join().expect("second link thread"),
            ]
        });

        assert_eq!(linked.iter().filter(|linked| **linked).count(), 1);
        assert!(destination.is_file());
        assert_eq!(
            std::fs::read(&destination).expect("read destination"),
            b"backup"
        );
    }
}
