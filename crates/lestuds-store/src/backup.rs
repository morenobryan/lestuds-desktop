//! Verified SQLite backups and filename-based retention.
//!
//! Publishing uses a hard link so a destination is created atomically and can
//! never overwrite an existing backup. Hard links work on the local macOS/Linux
//! filesystems the app targets; a filesystem without hard-link support (for
//! example exFAT or some network shares) fails the backup with an actionable
//! I/O error instead of falling back to an overwriting rename.
//!
//! Additional copies taken in the same second use a bounded numeric suffix
//! (`lestuds-YYYY-MM-DD-HHMMSS-N.db`) so two simultaneous manual backups both
//! succeed with distinct files.

use std::fmt::Write as _;
#[cfg(unix)]
use std::fs::File;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time};

use crate::error::StoreError;
use crate::{lock_reader, user_version, Store};

/// Number of newest backups kept by default.
pub const DEFAULT_BACKUP_RETENTION: usize = 14;

/// Highest `-N` suffix tried when the date and `-HHMMSS` names are occupied.
///
/// This bounds the same-second retry loop. A hundred simultaneous manual
/// backups in one second is far beyond the interactive path; exhausting the
/// range returns an actionable error and leaves the existing files untouched.
pub const MAX_BACKUP_COLLISION_SUFFIX: u32 = 99;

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
    /// The calendar stamp encoded in the file name, not the instant the backup
    /// actually ran.
    ///
    /// It is always UTC-shaped: a date-only name is midnight UTC and a
    /// `-HHMMSS` name is that wall-clock time interpreted as UTC. The name is
    /// the durable record, so a backup taken at 23:30 in UTC-05:00 is stamped
    /// `2026-12-01T00:00:00Z` and still belongs to the local day 1 December.
    /// Display only the date unless [`BackupInfo::has_time`] is true, and never
    /// treat the value as an instant for drift or age calculations.
    pub created_at: OffsetDateTime,
    /// Size of the backup database in bytes.
    pub size_bytes: u64,
    /// Whether the name carries a real `HHMMSS` same-day suffix.
    ///
    /// A date-only name has no time of day; `created_at` is midnight only
    /// because that is the encoding, so callers must not display a time for it.
    pub has_time: bool,
    /// The numeric collision suffix (`-N`) for a later copy in the same second.
    ///
    /// Zero means the date-only or plain `-HHMMSS` name. This orders copies
    /// taken in one second without inventing a sub-second timestamp. Parsing
    /// accepts only the same bounded range the writer creates,
    /// `1..=MAX_BACKUP_COLLISION_SUFFIX`; a larger suffix is not a backup name.
    pub sequence: u32,
}

/// The result of a verified backup followed by retention pruning.
#[derive(Debug)]
pub struct BackupRun {
    /// The backup that was published successfully.
    pub backup: BackupInfo,
    /// How many old matching files pruning removed.
    ///
    /// A prune that fails partway still reports the files it removed before the
    /// first error, alongside the warning. Only the CLI prints this partial
    /// count; Settings shows the warning without it.
    pub pruned: usize,
    /// A prune failure after the backup itself succeeded.
    ///
    /// The backup is complete and usable; callers should report this as a
    /// warning rather than turning the whole operation into a failure.
    pub warning: Option<StoreError>,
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
    /// Returns [`StoreError::InvalidBackupPath`] for an empty directory or when
    /// every same-second destination is occupied, [`StoreError::Io`] if the
    /// directory cannot be created or the copy cannot be published,
    /// [`StoreError::HardLinksUnsupported`] when the destination filesystem
    /// reports `ENOTSUP`/`EOPNOTSUPP` for the publication link,
    /// [`StoreError::Sqlite`] if `VACUUM INTO` fails, or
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
    /// Symlinks are inspected with `symlink_metadata`, so a link is never
    /// followed or reported as a backup. A missing directory is treated as
    /// empty. `created_at` is reconstructed from the name as a UTC-shaped
    /// calendar stamp (see [`BackupInfo::created_at`]).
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
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some((created_at, has_time, sequence)) = parse_backup_name(name) else {
                continue;
            };
            // A dangling symlink or a file deleted after `read_dir` reports
            // NotFound here; it is simply not a backup we can list.
            // `symlink_metadata` never follows a link, so a link whose target
            // happens to be a backup database is skipped rather than exposed.
            let metadata = match fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if !metadata.is_file() {
                continue;
            }
            backups.push(BackupInfo {
                path: entry.path(),
                created_at,
                size_bytes: metadata.len(),
                has_time,
                sequence,
            });
        }

        backups.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then(left.sequence.cmp(&right.sequence))
                .then_with(|| left.path.cmp(&right.path))
        });
        Ok(backups)
    }

    /// Delete matching backups in `dir` beyond the newest `keep`.
    ///
    /// Only files recognised by [`Store::list_backups`] are considered;
    /// unrelated files and subdirectories are never touched. A deletion failure
    /// is returned, but files removed before it counted toward
    /// [`Store::prune_backups_partial`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the directory cannot be listed or a backup
    /// cannot be deleted.
    pub fn prune_backups(&self, dir: &Path, keep: usize) -> Result<usize, StoreError> {
        let (removed, error) = self.prune_backups_partial(dir, keep);
        error.map_or(Ok(removed), Err)
    }

    /// Delete matching backups beyond the newest `keep`, reporting partial work.
    ///
    /// Returns the number of files actually removed together with the first
    /// deletion error, if any. A listing error removes nothing and is returned
    /// as the error. This lets the CLI and Settings say "removed N, then
    /// failed" instead of discarding an accurate partial count.
    pub fn prune_backups_partial(&self, dir: &Path, keep: usize) -> (usize, Option<StoreError>) {
        let backups = match self.list_backups(dir) {
            Ok(backups) => backups,
            Err(error) => return (0, Some(error)),
        };
        let remove_count = backups.len().saturating_sub(keep);
        let mut removed = 0;
        for backup in backups.iter().take(remove_count) {
            // A file can disappear between the listing and the deletion, for
            // example when two prunes overlap. That is already the outcome this
            // call wants, so it is not an error.
            match remove_file_if_present(&backup.path) {
                Ok(true) => removed += 1,
                Ok(false) => {}
                Err(error) => return (removed, Some(error)),
            }
        }
        (removed, None)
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

    /// Take a backup and then prune, keeping a successful backup when only
    /// pruning fails.
    ///
    /// The returned [`BackupRun`] always contains a complete, verified backup
    /// when the outer `Result` is `Ok`. A prune error is carried as
    /// [`BackupRun::warning`] together with the partial count in
    /// [`BackupRun::pruned`], so the caller can print the path and still exit
    /// successfully; a backup error is returned as the outer error.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Store::backup_now`] when the backup itself
    /// cannot be taken.
    pub fn backup_and_prune(
        &self,
        dir: &Path,
        now: OffsetDateTime,
        keep: usize,
    ) -> Result<BackupRun, StoreError> {
        self.backup_and_prune_with(dir, now, keep, |store, dir, keep| {
            store.prune_backups_partial(dir, keep)
        })
    }

    fn backup_and_prune_with<F>(
        &self,
        dir: &Path,
        now: OffsetDateTime,
        keep: usize,
        prune: F,
    ) -> Result<BackupRun, StoreError>
    where
        F: FnOnce(&Self, &Path, usize) -> (usize, Option<StoreError>),
    {
        let backup = self.backup_now(dir, now)?;
        let (pruned, warning) = prune(self, dir, keep);
        Ok(BackupRun {
            backup,
            pruned,
            warning,
        })
    }

    fn write_backup(
        &self,
        dir: &Path,
        temporary: &Path,
        now: OffsetDateTime,
    ) -> Result<BackupInfo, StoreError> {
        // `VACUUM INTO` reads one WAL snapshot, so it runs on a pooled reader and never
        // holds the writer mutex; writers carry on while the copy is made. The schema
        // version is read on the same connection around the copy; a migration landing in
        // between (another process) fails the backup instead of mislabelling it.
        let expected_version = {
            let conn = lock_reader(self);
            let before = user_version(&conn)?;
            let target = temporary.to_str().ok_or_else(|| {
                StoreError::InvalidBackupPath("backup path is not valid UTF-8".to_string())
            })?;
            conn.execute("VACUUM INTO ?1", [target])?;
            let after = user_version(&conn)?;
            drop(conn);
            if before != after {
                return Err(StoreError::BackupVerification(format!(
                    "schema version changed from {before} to {after} during the backup"
                )));
            }
            before
        };

        verify_backup_version(temporary, expected_version)?;

        OpenOptions::new().write(true).open(temporary)?.sync_all()?;

        let destination = publish_backup(dir, temporary, now)?;

        // The filename is the durable record. Re-list so a just-taken backup
        // reports exactly the same metadata (UTC reconstruction, size, suffix
        // and sequence) as a later `list_backups` call.
        self.list_backups(dir)?
            .into_iter()
            .find(|info| info.path == destination)
            .ok_or_else(|| {
                StoreError::InvalidBackupPath(format!(
                    "published backup {} was not found in the directory",
                    destination.display()
                ))
            })
    }
}

fn validate_backup_dir(dir: &Path) -> Result<(), StoreError> {
    if dir.as_os_str().is_empty() {
        return Err(StoreError::InvalidBackupPath(
            "backup directory cannot be empty".to_string(),
        ));
    }
    // `paths::resolve_home` accepts any `LESTUDS_HOME`, including relative paths
    // and `..` segments. The backup directory is derived from that value, and
    // the OS resolves it when creating the directory and linking the copy, so
    // an explicit traversal check here would reject a home the rest of the app
    // accepts.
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

fn backup_path(dir: &Path, now: OffsetDateTime, time: Option<Time>, sequence: u32) -> PathBuf {
    let date = now.date();
    let mut name = format!(
        "{BACKUP_PREFIX}{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    );
    if let Some(time) = time {
        let _ = write!(
            name,
            "{TIME_SEPARATOR}{:02}{:02}{:02}",
            time.hour(),
            time.minute(),
            time.second()
        );
        if sequence > 0 {
            let _ = write!(name, "{TIME_SEPARATOR}{sequence}");
        }
    }
    name.push_str(BACKUP_SUFFIX);
    dir.join(name)
}

/// Publish `temporary` under the first free same-day name.
///
/// `hard_link` is the race-safe primitive: it creates the destination only when
/// that name does not already exist, so two backups that both see a free date
/// name cannot both succeed there and cannot rename over one another. When the
/// date and `-HHMMSS` names are occupied, the next free bounded `-N` suffix is
/// used, so two simultaneous manual backups both succeed. The parent directory
/// is synced after the link, then the temporary name is removed (best effort; a
/// leftover is swept on a later backup).
///
/// If the directory sync fails, the just-published file is unlinked before the
/// error is returned. That leaves the temporary copy (which the caller removes)
/// rather than reporting a backup that is not durable.
fn publish_backup(
    dir: &Path,
    temporary: &Path,
    now: OffsetDateTime,
) -> Result<PathBuf, StoreError> {
    publish_backup_with(dir, temporary, now, sync_directory)
}

fn publish_backup_with<F>(
    dir: &Path,
    temporary: &Path,
    now: OffsetDateTime,
    sync: F,
) -> Result<PathBuf, StoreError>
where
    F: FnOnce(&Path) -> Result<(), StoreError>,
{
    let mut candidates = Vec::with_capacity(2 + MAX_BACKUP_COLLISION_SUFFIX as usize);
    candidates.push(backup_path(dir, now, None, 0));
    candidates.push(backup_path(dir, now, Some(now.time()), 0));
    for sequence in 1..=MAX_BACKUP_COLLISION_SUFFIX {
        candidates.push(backup_path(dir, now, Some(now.time()), sequence));
    }

    let mut published = None;
    for candidate in &candidates {
        if link_if_absent(temporary, candidate)? {
            published = Some(candidate.clone());
            break;
        }
    }

    let Some(destination) = published else {
        let last = candidates
            .last()
            .cloned()
            .unwrap_or_else(|| backup_path(dir, now, Some(now.time()), 0));
        return Err(StoreError::InvalidBackupPath(format!(
            "a backup already exists for this second: {}",
            last.display()
        )));
    };

    if let Err(error) = sync(dir) {
        let _ = fs::remove_file(&destination);
        return Err(error);
    }
    let _ = fs::remove_file(temporary);
    Ok(destination)
}

fn link_if_absent(existing: &Path, destination: &Path) -> Result<bool, StoreError> {
    match fs::hard_link(existing, destination) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) if is_hard_link_unsupported(&error) => {
            Err(StoreError::HardLinksUnsupported(error))
        }
        Err(error) => Err(error.into()),
    }
}

/// Whether a hard-link failure means the destination filesystem cannot link.
///
/// Only a genuine "operation not supported" counts: `ENOTSUP` (macOS 45) and
/// `EOPNOTSUPP` (Linux 95), or the portable [`std::io::ErrorKind::Unsupported`].
/// A plain `EPERM`/`EACCES` is an ordinary permission problem and is reported as
/// [`StoreError::Io`] instead of the hard-link guidance.
fn is_hard_link_unsupported(error: &std::io::Error) -> bool {
    matches!(error.kind(), std::io::ErrorKind::Unsupported)
        || matches!(error.raw_os_error(), Some(45 | 95))
}

pub(crate) fn sync_directory(dir: &Path) -> Result<(), StoreError> {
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

fn parse_backup_name(name: &str) -> Option<(OffsetDateTime, bool, u32)> {
    let stem = name
        .strip_prefix(BACKUP_PREFIX)?
        .strip_suffix(BACKUP_SUFFIX)?;
    let bytes = stem.as_bytes();

    if bytes.len() == DATE_WIDTH {
        let date = parse_date(stem)?;
        return Some((
            PrimitiveDateTime::new(date, Time::MIDNIGHT).assume_utc(),
            false,
            0,
        ));
    }

    if bytes.get(DATE_WIDTH).copied()? != TIME_SEPARATOR as u8 {
        return None;
    }
    let date_text = stem.get(..DATE_WIDTH)?;
    let time_text = stem.get(DATE_WIDTH + 1..DATE_WIDTH + 1 + TIME_WIDTH)?;
    let remainder = stem.get(DATE_WIDTH + 1 + TIME_WIDTH..)?;
    let sequence = if remainder.is_empty() {
        0
    } else {
        let sequence_text = remainder.strip_prefix(TIME_SEPARATOR)?;
        let sequence: u32 = sequence_text.parse().ok()?;
        // Match the writer's bound: names with a larger (or zero) suffix are not
        // backups this store can have produced, so they are not listed either.
        if sequence == 0 || sequence > MAX_BACKUP_COLLISION_SUFFIX {
            return None;
        }
        sequence
    };

    let date = parse_date(date_text)?;
    let time = parse_time(time_text)?;
    Some((
        PrimitiveDateTime::new(date, time).assume_utc(),
        true,
        sequence,
    ))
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
    use std::io;
    use std::sync::{Arc, Barrier};

    use time::OffsetDateTime;

    use super::{
        is_hard_link_unsupported, link_if_absent, parse_backup_name, publish_backup_with,
        remove_file_if_present, validate_backup_dir, MAX_BACKUP_COLLISION_SUFFIX,
    };
    use crate::{Store, StoreError};

    #[test]
    fn hard_link_unsupported_errors_are_actionable_and_include_the_os_error() {
        for error in [
            io::Error::from_raw_os_error(45), // ENOTSUP on macOS
            io::Error::from_raw_os_error(95), // EOPNOTSUPP on Linux
            io::Error::new(io::ErrorKind::Unsupported, "no links here"),
        ] {
            assert!(is_hard_link_unsupported(&error));
        }
        // EPERM (1), EACCES (13) and ENOENT (2) are ordinary I/O failures, not
        // evidence that the filesystem omits hard links.
        for error in [
            io::Error::from_raw_os_error(1),
            io::Error::from_raw_os_error(13),
            io::Error::from_raw_os_error(2),
            io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        ] {
            assert!(!is_hard_link_unsupported(&error));
        }

        let message =
            StoreError::HardLinksUnsupported(io::Error::from_raw_os_error(45)).to_string();
        assert!(
            message.starts_with("filesystem does not support hard links ("),
            "{message}"
        );
        assert!(
            message.contains("45"),
            "the OS error is included: {message}"
        );
        assert!(message.contains("choose a local APFS/ext4 data directory"));
    }

    #[test]
    fn backup_directories_may_traverse_like_a_resolved_home() {
        assert!(validate_backup_dir(std::path::Path::new("a/../b")).is_ok());
        assert!(validate_backup_dir(std::path::Path::new("backups")).is_ok());
        assert!(validate_backup_dir(std::path::Path::new("")).is_err());
    }

    #[test]
    fn parse_backup_name_accepts_only_complete_calendar_names() {
        let cases = [
            ("lestuds-2026-12-01.db", Some((false, 0))),
            ("lestuds-2026-12-01-120000.db", Some((true, 0))),
            ("lestuds-2026-12-01-120000-1.db", Some((true, 1))),
            (
                "lestuds-2026-12-01-120000-99.db",
                Some((true, MAX_BACKUP_COLLISION_SUFFIX)),
            ),
            // The writer never exceeds the bounded suffix range; a larger
            // sequence is not a backup name.
            ("lestuds-2026-12-01-120000-100.db", None),
            ("lestuds-2026-12-01-120000-126000.db", None),
            // Invalid dates.
            ("lestuds-2026-02-30.db", None),
            ("lestuds-2026-13-01.db", None),
            ("lestuds-2026-00-01.db", None),
            ("lestuds-2026-12-00.db", None),
            // Invalid times.
            ("lestuds-2026-12-01-126000.db", None),
            ("lestuds-2026-12-01-240000.db", None),
            ("lestuds-2026-12-01-120060.db", None),
            // Zero and malformed sequence suffixes.
            ("lestuds-2026-12-01-120000-0.db", None),
            ("lestuds-2026-12-01-120000-x.db", None),
            ("lestuds-2026-12-01-120000-1-2.db", None),
            // 3-digit and 5-digit years are not the encoded width.
            ("lestuds-999-12-01.db", None),
            ("lestuds-12026-12-01.db", None),
            // Incomplete names and wrong prefixes/suffixes.
            ("lestuds-2026-12.db", None),
            ("lestuds-2026-12-01-120000", None),
            ("lestuds-2026-12-01.txt", None),
            ("other-2026-12-01.db", None),
            ("lestuds-2026-12-01.db.tmp", None),
        ];

        for (name, expected) in cases {
            let parsed = parse_backup_name(name);
            match expected {
                Some((has_time, sequence)) => {
                    let (_, actual_time, actual_sequence) =
                        parsed.unwrap_or_else(|| panic!("{name} should parse"));
                    assert_eq!(actual_time, has_time, "{name}");
                    assert_eq!(actual_sequence, sequence, "{name}");
                }
                None => assert!(parsed.is_none(), "{name} should be rejected"),
            }
        }
    }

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

    #[test]
    fn two_temporary_copies_race_the_date_and_timed_destinations() {
        let dir = tempfile::tempdir().expect("tempdir");
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("fixed timestamp");
        let first_temp = dir.path().join(".lestuds-backup-1-0.tmp");
        let second_temp = dir.path().join(".lestuds-backup-1-1.tmp");
        std::fs::write(&first_temp, b"first").expect("first temporary");
        std::fs::write(&second_temp, b"second").expect("second temporary");

        let barrier = Arc::new(Barrier::new(2));
        let published = std::thread::scope(|scope| {
            let backups = dir.path();
            let first_barrier = Arc::clone(&barrier);
            let second_barrier = Arc::clone(&barrier);
            let first = scope.spawn(move || {
                first_barrier.wait();
                super::publish_backup(backups, &first_temp, now).expect("first publish")
            });
            let second = scope.spawn(move || {
                second_barrier.wait();
                super::publish_backup(backups, &second_temp, now).expect("second publish")
            });
            [
                first.join().expect("first publish thread"),
                second.join().expect("second publish thread"),
            ]
        });

        let date_path = super::backup_path(dir.path(), now, None, 0);
        let timed_path = super::backup_path(dir.path(), now, Some(now.time()), 0);
        let mut destinations = published.to_vec();
        destinations.sort();
        let mut expected = vec![date_path.clone(), timed_path.clone()];
        expected.sort();
        assert_eq!(destinations, expected, "one date-only and one timed copy");
        assert!(date_path.is_file());
        assert!(timed_path.is_file());

        let mut contents = [
            std::fs::read(&published[0]).expect("read first destination"),
            std::fs::read(&published[1]).expect("read second destination"),
        ];
        contents.sort();
        assert_eq!(contents, [b"first".to_vec(), b"second".to_vec()]);
    }

    #[test]
    fn a_directory_sync_failure_unlinks_the_published_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let temporary = dir.path().join(".lestuds-backup-1-0.tmp");
        std::fs::write(&temporary, b"backup").expect("write temporary");
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("fixed timestamp");

        let error = publish_backup_with(dir.path(), &temporary, now, |_| {
            Err(StoreError::Io(io::Error::other(
                "forced directory sync failure",
            )))
        })
        .expect_err("sync failure must be reported");

        assert!(matches!(error, StoreError::Io(_)));
        assert!(
            std::fs::read_dir(dir.path())
                .expect("read backup directory")
                .all(|entry| !entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".db")),
            "a failed directory sync must unlink the just-published copy"
        );
        assert!(
            temporary.is_file(),
            "the caller still owns the temporary file"
        );
    }

    #[test]
    fn a_prune_failure_does_not_discard_the_successful_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut store = Store::open(&dir.path().join("t.db")).expect("open store");
        store.migrate().expect("migrate");
        let backups = dir.path().join("backups");
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("fixed timestamp");

        let run = store
            .backup_and_prune_with(&backups, now, 14, |_, _, _| {
                (
                    2,
                    Some(StoreError::Io(io::Error::other("forced prune failure"))),
                )
            })
            .expect("the backup itself succeeded");

        assert!(run.backup.path.is_file());
        assert_eq!(run.pruned, 2, "a partial prune count is preserved");
        assert!(run
            .warning
            .as_ref()
            .is_some_and(|warning| warning.to_string().contains("forced prune failure")));
    }
}
