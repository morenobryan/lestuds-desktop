//! The `backup` subcommand: take a verified copy and prune old ones.

use std::process::ExitCode;

use anyhow::Context;
use lestuds_store::{local_now, paths, BackupRun, Store, DEFAULT_BACKUP_RETENTION};

/// Arguments for `lestuds backup`.
#[derive(Debug, clap::Args)]
pub struct BackupArgs {}

/// Run `lestuds backup`, returning the process exit code.
///
/// The verified copy is written under `<home>/backups`, then retention keeps the
/// newest [`DEFAULT_BACKUP_RETENTION`] matching files. The printed line is the
/// backup path, suitable for scripts.
///
/// # Errors
///
/// Returns an error for any storage failure while opening, migrating, backing
/// up or pruning.
pub fn run(_args: &BackupArgs) -> anyhow::Result<ExitCode> {
    let home = paths::resolve_home().context("resolve the lestuds data directory")?;
    let database = super::existing_database(&home)?;
    let mut store = Store::open(&database).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let backups = paths::backups_dir(&home);
    let run = store
        .backup_and_prune(&backups, local_now(), DEFAULT_BACKUP_RETENTION)
        .context("back up the database")?;

    let (path, warning) = report(&run);
    println!("{path}");
    if let Some(warning) = warning {
        // The backup path is valid; pruning is best effort after a success.
        eprintln!("warning: {warning}");
    }
    Ok(ExitCode::SUCCESS)
}

/// The path plus an optional prune warning, independent of stdout/stderr.
fn report(run: &BackupRun) -> (String, Option<String>) {
    (
        run.backup.path.display().to_string(),
        run.warning.as_ref().map(|warning| {
            if run.pruned == 0 {
                format!("prune failed: {warning}")
            } else {
                format!(
                    "prune failed after removing {} old {}: {warning}",
                    run.pruned,
                    if run.pruned == 1 { "backup" } else { "backups" },
                )
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use lestuds_store::{BackupInfo, BackupRun, StoreError};
    use time::OffsetDateTime;

    use super::report;

    #[test]
    fn a_prune_warning_still_reports_the_successful_backup() {
        let run = BackupRun {
            backup: BackupInfo {
                path: PathBuf::from("/tmp/backups/lestuds-2026-12-01.db"),
                created_at: OffsetDateTime::UNIX_EPOCH,
                size_bytes: 1,
                has_time: false,
                sequence: 0,
            },
            pruned: 2,
            warning: Some(StoreError::Io(io::Error::other("prune failed"))),
        };

        let (path, warning) = report(&run);
        assert_eq!(path, "/tmp/backups/lestuds-2026-12-01.db");
        let warning = warning.unwrap_or_default();
        assert!(warning.contains("prune failed"), "{warning}");
        assert!(
            warning.contains("after removing 2 old backups"),
            "a partial prune count must be reported: {warning}"
        );
    }
}
