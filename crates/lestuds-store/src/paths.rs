//! Resolve the lestuds data directory and database path.

use std::path::PathBuf;

use thiserror::Error;

use crate::config::Channel;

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
    resolve_home_for(
        Channel::current(),
        std::env::var_os(HOME_ENV),
        std::env::var_os("HOME"),
    )
}

/// Resolve the data directory for `channel` from explicit environment values.
///
/// # Errors
///
/// Returns an error for an empty override or when the system home cannot be used.
pub fn resolve_home_for(
    channel: Channel,
    override_dir: Option<std::ffi::OsString>,
    system_home: Option<std::ffi::OsString>,
) -> Result<PathBuf, HomeError> {
    if let Some(dir) = override_dir {
        if dir.is_empty() {
            return Err(HomeError::EmptyOverride);
        }
        return Ok(PathBuf::from(dir));
    }

    let home = PathBuf::from(system_home.ok_or(HomeError::MissingSystemHome)?);
    if !home.is_absolute() || !home.is_dir() {
        return Err(HomeError::InvalidSystemHome);
    }
    Ok(home
        .join("Library")
        .join("Application Support")
        .join(channel.home_dir_name()))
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

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn system_home() -> (tempfile::TempDir, Option<OsString>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().as_os_str().to_owned();
        (dir, Some(path))
    }

    #[test]
    fn default_home_differs_per_channel() {
        let (dir, home) = system_home();
        let base = dir.path().join("Library").join("Application Support");
        assert_eq!(
            resolve_home_for(Channel::Stable, None, home.clone()).expect("stable"),
            base.join("lestuds")
        );
        assert_eq!(
            resolve_home_for(Channel::Dev, None, home).expect("dev"),
            base.join("lestuds-dev")
        );
    }

    #[test]
    fn override_wins_on_every_channel() {
        let (_dir, home) = system_home();
        for channel in [Channel::Stable, Channel::Dev] {
            let got = resolve_home_for(channel, Some("/tmp/x".into()), home.clone());
            assert_eq!(got.expect("override"), PathBuf::from("/tmp/x"));
        }
    }

    #[test]
    fn empty_override_is_rejected() {
        assert!(matches!(
            resolve_home_for(Channel::Dev, Some(OsString::new()), None),
            Err(HomeError::EmptyOverride)
        ));
    }
}
