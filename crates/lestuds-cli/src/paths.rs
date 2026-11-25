//! Resolve the lestuds data directory and database path.

use std::path::PathBuf;

/// Environment variable that overrides the data directory.
const HOME_ENV: &str = "LESTUDS_HOME";

/// Name of the SQLite database file inside the data directory.
const DB_FILE: &str = "lestuds.db";

/// Resolve the lestuds data directory, creating it if it is missing.
///
/// Returns the value of `LESTUDS_HOME` when it is set, otherwise the platform
/// default (`~/Library/Application Support/lestuds` on macOS). Directory
/// creation is best-effort here; [`lestuds_store::Store::open`] also creates the
/// parent and reports failures authoritatively.
#[must_use]
pub fn resolve_home() -> PathBuf {
    let dir = std::env::var_os(HOME_ENV).map_or_else(default_home, PathBuf::from);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// The database path inside the resolved data directory.
#[must_use]
pub fn database_path(home: &std::path::Path) -> PathBuf {
    home.join(DB_FILE)
}

/// The platform default data directory: `~/Library/Application Support/lestuds`.
fn default_home() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("lestuds")
}
