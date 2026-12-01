//! Resolve the lestuds data directory and database path.

use std::path::PathBuf;

use thiserror::Error;

/// Environment variable that overrides the data directory.
const HOME_ENV: &str = "LESTUDS_HOME";

/// Name of the SQLite database file inside the data directory.
const DB_FILE: &str = "lestuds.db";

/// The lestuds data directory could not be resolved.
#[derive(Debug, Error)]
pub enum HomeError {
    /// The explicit override is empty.
    #[error("LESTUDS_HOME cannot be empty")]
    EmptyOverride,
    /// The system home is unset.
    #[error("HOME is unset; set LESTUDS_HOME")]
    MissingSystemHome,
    /// The system home is not an existing absolute directory.
    #[error("HOME must name an existing absolute directory; set LESTUDS_HOME")]
    InvalidSystemHome,
}

/// Resolve the lestuds data directory. The store creates it if needed.
///
/// Returns the value of `LESTUDS_HOME` when it is set, otherwise the platform
/// default (`~/Library/Application Support/lestuds` on macOS).
///
/// # Errors
///
/// Returns an error for an empty override or when the system home cannot be used.
pub fn resolve_home() -> Result<PathBuf, HomeError> {
    if let Some(dir) = std::env::var_os(HOME_ENV) {
        if dir.is_empty() {
            return Err(HomeError::EmptyOverride);
        }
        return Ok(PathBuf::from(dir));
    }

    let home = std::env::var_os("HOME").ok_or(HomeError::MissingSystemHome)?;
    let home = PathBuf::from(home);
    if !home.is_absolute() || !home.is_dir() {
        return Err(HomeError::InvalidSystemHome);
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

/// The directory that holds verified backups inside the resolved data directory.
#[must_use]
pub fn backups_dir(home: &std::path::Path) -> PathBuf {
    home.join("backups")
}
