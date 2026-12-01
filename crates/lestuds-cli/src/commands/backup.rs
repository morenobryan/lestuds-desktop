//! The `backup` subcommand: take a verified copy and prune old ones.

use std::process::ExitCode;

use anyhow::Context;
use lestuds_store::{local_now, paths, Store, DEFAULT_BACKUP_RETENTION};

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
    let mut store = Store::open(&paths::database_path(&home)).context("open the database")?;
    store.migrate().context("migrate the database")?;

    let backups = paths::backups_dir(&home);
    let info = store
        .backup_now(&backups, local_now())
        .context("back up the database")?;
    store
        .prune_backups(&backups, DEFAULT_BACKUP_RETENTION)
        .context("prune old backups")?;

    println!("{}", info.path.display());
    Ok(ExitCode::SUCCESS)
}
