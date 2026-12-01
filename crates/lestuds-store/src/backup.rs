//! Verified SQLite backups and filename-based retention.

use std::fs::{self, OpenOptions};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time};

use crate::error::StoreError;
use crate::{lock, user_version, Store};

/// Prefix shared by every backup database file.
const BACKUP_PREFIX: &str = "lestuds-";

/// Suffix shared by every backup database file.
const BACKUP_SUFFIX: &str = ".db";

/// Separates the date and the optional same-day time suffix.
const TIME_SEPARATOR: char = '-';

/// Width of the `YYYY-MM-DD` portion of a backup name.
const DATE_WIDTH: usize = 10;

/// Width of the `HHMMSS` same-day suffix.
const TIME_WIDTH: usize = 6;

/// Distinguishes temporary files created by concurrent backups in one process.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Metadata for one stored backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInfo {
    /// Absolute or caller-relative path to the backup database.
    pub path: PathBuf,
    /// When the backup was taken, or the date encoded in its name.
    pub created_at: OffsetDateTime,
    /// Size of the backup database in bytes.
    pub size_bytes: u64,
}

impl Store {
    /// Take a verified backup of this store inside `dir`.
    ///
    /// The database is copied with `VACUUM INTO` through a temporary file in
    /// `dir`, so active WAL content is included and the copy is consistent. The
    /// copy is opened and its `PRAGMA user_version` compared with the store's
    /// before it is synced and renamed to `lestuds-YYYY-MM-DD.db`, or to
    /// `lestuds-YYYY-MM-DD-HHMMSS.db` when that date already has a backup.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidBackupPath`] for an empty or traversing
    /// directory, [`StoreError::Io`] if the directory cannot be created or the
    /// rename fails, [`StoreError::Sqlite`] if `VACUUM INTO` fails, or
    /// [`StoreError::BackupVerification`] if the copy's schema differs. A failed
    /// backup leaves no partial destination file.
    pub fn backup_now(&self, dir: &Path, now: OffsetDateTime) -> Result<BackupInfo, StoreError> {
        validate_backup_dir(dir)?;
        fs::create_dir_all(dir)?;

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
            let Some(created_at) = parse_backup_name(name) else {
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
            fs::remove_file(&backup.path)?;
            removed += 1;
        }
        Ok(removed)
    }

    /// Report whether no backup exists for the local date of `now`.
    ///
    /// The date encoded in a backup's name is authoritative, so the check is
    /// idempotent per local day regardless of the time the backup ran.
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
        let destination = destination_path(dir, now)?;
        fs::rename(temporary, &destination)?;

        Ok(BackupInfo {
            path: destination,
            created_at: now,
            size_bytes,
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
            ".lestuds-backup-{}-{sequence}.tmp",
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

fn destination_path(dir: &Path, now: OffsetDateTime) -> Result<PathBuf, StoreError> {
    let date = now.date();
    let stem = format!(
        "{BACKUP_PREFIX}{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    );
    let date_path = dir.join(format!("{stem}{BACKUP_SUFFIX}"));
    if !date_path.try_exists()? {
        return Ok(date_path);
    }

    let time = now.time();
    let time_path = dir.join(format!(
        "{stem}{TIME_SEPARATOR}{:02}{:02}{:02}{BACKUP_SUFFIX}",
        time.hour(),
        time.minute(),
        time.second()
    ));
    if !time_path.try_exists()? {
        return Ok(time_path);
    }

    Err(StoreError::InvalidBackupPath(format!(
        "a backup already exists for this second: {}",
        time_path.display()
    )))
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

fn parse_backup_name(name: &str) -> Option<OffsetDateTime> {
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
    let time = match time_text {
        Some(text) => parse_time(text)?,
        None => Time::MIDNIGHT,
    };
    Some(PrimitiveDateTime::new(date, time).assume_utc())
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
