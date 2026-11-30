//! Shared `config.json` and bearer-token files for the desktop app, API and CLI.
//!
//! Both files live in the data directory resolved by [`crate::paths::resolve_home`].
//! Writes go through a temporary file in the same directory and an atomic rename, and
//! the token is always written with mode `0600`. A missing file is created from
//! defaults on first use; an existing invalid file is reported instead of reset, so a
//! configuration mistake never silently replaces credentials or settings.

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use lestuds_core::SectionId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Name of the configuration file inside the data directory.
const CONFIG_FILE: &str = "config.json";

/// Name of the bearer-token file inside the data directory.
const TOKEN_FILE: &str = "token";

/// Number of random bytes in a bearer token.
const TOKEN_BYTES: usize = 32;

/// Default loopback port for the local API.
pub const DEFAULT_PORT: u16 = 8765;

/// Errors that can occur while loading or saving configuration and tokens.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// A filesystem operation failed.
    #[error("io: {0}")]
    Io(#[from] io::Error),

    /// A configuration file was not valid JSON or could not be encoded.
    #[error("invalid config: {0}")]
    InvalidConfig(#[from] serde_json::Error),

    /// The token file did not contain a 32-byte base64url token.
    #[error("invalid token file")]
    InvalidToken,

    /// The operating system random source failed.
    #[error("could not read random bytes: {0}")]
    Random(String),

    /// The data directory path had no parent directory.
    #[error("the data directory has no parent")]
    MissingParent,
}

/// User-visible configuration shared by the desktop app, API and CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Loopback port the API binds (requires a restart to change).
    pub port: u16,
    /// File captures in the last-used lane instead of the inbox.
    pub auto_file_captures: bool,
    /// Last lane used for a successful assignment, consulted by auto-file.
    pub default_section_id: Option<SectionId>,
    /// Chrome extension origins approved through pairing.
    pub paired_origins: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            auto_file_captures: false,
            default_section_id: None,
            paired_origins: Vec::new(),
        }
    }
}

impl Config {
    /// The configuration file path inside `home`.
    #[must_use]
    pub fn path(home: &Path) -> PathBuf {
        home.join(CONFIG_FILE)
    }

    /// Load the configuration, creating the data directory and a default file when the
    /// file does not exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::InvalidConfig`] when an existing file cannot be parsed,
    /// and [`ConfigError::Io`] when it cannot be read or the default cannot be written.
    pub fn load(home: &Path) -> Result<Self, ConfigError> {
        match fs::read(Self::path(home)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save(home)?;
                Ok(config)
            }
            Err(error) => Err(ConfigError::Io(error)),
        }
    }

    /// Atomically write the configuration to `home`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Io`] when the data directory or temporary file cannot be
    /// written, or [`ConfigError::InvalidConfig`] when the document cannot be encoded.
    pub fn save(&self, home: &Path) -> Result<(), ConfigError> {
        let bytes = serde_json::to_vec_pretty(self)?;
        write_atomic(&Self::path(home), &bytes, 0o600)
    }
}

/// The bearer token used by the local API, stored in a `0600` file.
///
/// The value is not exposed by [`fmt::Debug`], so accidental logging cannot leak it.
#[derive(Clone)]
pub struct Token(String);

impl Token {
    /// The token file path inside `home`.
    #[must_use]
    pub fn path(home: &Path) -> PathBuf {
        home.join(TOKEN_FILE)
    }

    /// Load the token, creating a new 32-byte base64url token when the file does not
    /// exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::InvalidToken`] when an existing file is not a 32-byte
    /// base64url value, [`ConfigError::Random`] when the random source fails, and
    /// [`ConfigError::Io`] when the file cannot be read or written.
    pub fn load_or_create(home: &Path) -> Result<Self, ConfigError> {
        match fs::read_to_string(Self::path(home)) {
            Ok(existing) => Self::parse(&existing),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let token = Self::generate()?;
                token.save(home)?;
                Ok(token)
            }
            Err(error) => Err(ConfigError::Io(error)),
        }
    }

    /// The token value, for the `Authorization: Bearer` header and pairing delivery.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Compare a candidate token in constant time.
    #[must_use]
    pub fn verify(&self, candidate: &str) -> bool {
        if candidate.len() != self.0.len() {
            return false;
        }
        bool::from(subtle::ConstantTimeEq::ct_eq(
            self.0.as_bytes(),
            candidate.as_bytes(),
        ))
    }

    fn parse(existing: &str) -> Result<Self, ConfigError> {
        let candidate = existing.trim_end_matches(['\n', '\r']);
        let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(candidate)
            .map_err(|_| ConfigError::InvalidToken)?;
        if decoded.len() != TOKEN_BYTES {
            return Err(ConfigError::InvalidToken);
        }
        Ok(Self(candidate.to_string()))
    }

    fn generate() -> Result<Self, ConfigError> {
        let mut bytes = [0_u8; TOKEN_BYTES];
        getrandom::fill(&mut bytes).map_err(|error| ConfigError::Random(error.to_string()))?;
        Ok(Self(
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes),
        ))
    }

    fn save(&self, home: &Path) -> Result<(), ConfigError> {
        write_atomic(&Self::path(home), self.0.as_bytes(), 0o600)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Token(\"<redacted>\")")
    }
}

/// Ensure the data directory, configuration and token exist, returning the loaded pair.
///
/// The first entry point to call this wins; the operations are idempotent and each file
/// is written atomically.
///
/// # Errors
///
/// Propagates [`Config::load`] and [`Token::load_or_create`] failures.
pub fn init(home: &Path) -> Result<(Config, Token), ConfigError> {
    let config = Config::load(home)?;
    let token = Token::load_or_create(home)?;
    Ok((config, token))
}

/// Write `bytes` to a temporary file beside `path`, apply `mode`, then rename it into
/// place so a crash never leaves a half-written configuration or token.
fn write_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<(), ConfigError> {
    let parent = path.parent().ok_or(ConfigError::MissingParent)?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    set_mode(temporary.path(), mode)?;
    temporary
        .persist(path)
        .map_err(|error| ConfigError::Io(error.error))?;
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}
