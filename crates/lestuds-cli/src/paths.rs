//! Resolve the lestuds data directory and database path.

use std::path::PathBuf;

use anyhow::{bail, Context};

/// Environment variable that overrides the data directory.
const HOME_ENV: &str = "LESTUDS_HOME";

/// Name of the SQLite database file inside the data directory.
const DB_FILE: &str = "lestuds.db";

/// Resolve the lestuds data directory. The store creates it if needed.
///
/// Returns the value of `LESTUDS_HOME` when it is set, otherwise the platform
/// default (`~/Library/Application Support/lestuds` on macOS).
///
/// # Errors
///
/// Returns an error for an empty override or when the system home cannot be used.
pub fn resolve_home() -> anyhow::Result<PathBuf> {
    if let Some(dir) = std::env::var_os(HOME_ENV) {
        if dir.is_empty() {
            bail!("{HOME_ENV} cannot be empty");
        }
        return Ok(PathBuf::from(dir));
    }

    let home = std::env::var_os("HOME").context("HOME is unset; set LESTUDS_HOME")?;
    let home = PathBuf::from(home);
    if !home.is_absolute() || !home.is_dir() {
        bail!("HOME must name an existing absolute directory; set LESTUDS_HOME");
    }
    Ok(home
        .join("Library")
        .join("Application Support")
        .join("lestuds"))
}

/// The database path inside the resolved data directory.
#[must_use]
pub fn database_path(home: &std::path::Path) -> PathBuf {
    home.join(DB_FILE)
}
