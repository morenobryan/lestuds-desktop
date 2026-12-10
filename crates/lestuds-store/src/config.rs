//! Shared `config.json` and bearer-token files for the desktop app, API and CLI.
//!
//! Both files live in the data directory resolved by [`crate::paths::resolve_home`].
//! Writes go through a temporary file in the same directory and an atomic rename, and
//! the token is always written with mode `0600`. A missing file is created from
//! defaults on first use; an existing invalid file is reported instead of reset, so a
//! configuration mistake never silently replaces credentials or settings.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use base64::Engine as _;
use lestuds_core::SectionId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{freshness::RunKind, Store, StoreError};

/// Name of the configuration file inside the data directory.
const CONFIG_FILE: &str = "config.json";

/// Name of the bearer-token file inside the data directory.
const TOKEN_FILE: &str = "token";

/// Number of random bytes in a bearer token.
const TOKEN_BYTES: usize = 32;

/// Attempts to read a token after losing the exclusive-create race.
const CREATE_RETRY_ATTEMPTS: usize = 20;

/// Delay between attempts to read a token that another process is creating.
const CREATE_RETRY_DELAY: Duration = Duration::from_millis(5);

/// The widget's default time budget in minutes, as the Mac's default moment.
pub const DEFAULT_WIDGET_MINUTES: u32 = 15;

const fn default_widget_minutes() -> u32 {
    DEFAULT_WIDGET_MINUTES
}

/// Default loopback port for the stable channel's local API.
pub const DEFAULT_PORT: u16 = 8765;

/// Default loopback port for the dev channel's local API.
pub const DEV_PORT: u16 = 8766;

/// The release channel a binary was built for.
///
/// It is fixed at compile time from `LESTUDS_CHANNEL` (`dev` or `stable`, default
/// `stable`), so the stable and dev apps keep separate data and ports and can
/// run side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// The everyday app.
    Stable,
    /// The development app.
    Dev,
}

impl Channel {
    /// The channel baked into this build.
    #[must_use]
    pub fn current() -> Self {
        Self::parse(option_env!("LESTUDS_CHANNEL"))
    }

    /// Parse a channel name; anything but `dev` is stable.
    #[must_use]
    pub fn parse(name: Option<&str>) -> Self {
        match name.map(str::trim) {
            Some("dev") => Self::Dev,
            _ => Self::Stable,
        }
    }

    /// The default API port for this channel.
    #[must_use]
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Stable => DEFAULT_PORT,
            Self::Dev => DEV_PORT,
        }
    }

    /// The data directory name under `Application Support`.
    #[must_use]
    pub const fn home_dir_name(self) -> &'static str {
        match self {
            Self::Stable => "lestuds",
            Self::Dev => "lestuds-dev",
        }
    }

    /// The user-visible app name.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Stable => "Lestuds",
            Self::Dev => "Lestuds Dev",
        }
    }
}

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

    /// The token file could not be restricted to owner-only permissions.
    #[error("token file is not private (mode {0:o})")]
    InsecureTokenPermissions(u32),

    /// The operating system random source failed.
    #[error("could not read random bytes: {0}")]
    Random(String),

    /// The data directory path had no parent directory.
    #[error("the data directory has no parent")]
    MissingParent,

    /// A configured section command is malformed.
    #[error("invalid section command: {0}")]
    InvalidCommand(String),
}

/// Direct argv commands that keep one section current.
///
/// Commands run without a shell; each `Vec` is the executable followed by its
/// arguments. An empty vector means the section has no command for that kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandSpec {
    /// The command that proposes new material for the section.
    pub refresh: Vec<String>,
    /// The command that audits material already in the section.
    pub audit: Vec<String>,
}

impl CommandSpec {
    /// The configured argv for `kind`, or `None` when it is unset.
    #[must_use]
    pub fn argv(&self, kind: RunKind) -> Option<&[String]> {
        let argv = match kind {
            RunKind::Refresh => &self.refresh,
            RunKind::Audit => &self.audit,
        };
        (!argv.is_empty()).then_some(argv.as_slice())
    }

    fn validate(&self, section: &str) -> Result<(), ConfigError> {
        validate_argv(&self.refresh, section, "refresh")?;
        validate_argv(&self.audit, section, "audit")
    }
}

fn validate_argv(argv: &[String], section: &str, kind: &str) -> Result<(), ConfigError> {
    if argv.is_empty() {
        return Ok(());
    }
    let Some(executable) = argv.first() else {
        return Ok(());
    };
    if executable.is_empty() {
        return Err(ConfigError::InvalidCommand(format!(
            "section {section} {kind} command has an empty executable"
        )));
    }
    if argv.iter().any(|argument| argument.contains('\0')) {
        return Err(ConfigError::InvalidCommand(format!(
            "section {section} {kind} command contains a NUL byte"
        )));
    }
    Ok(())
}

/// Reject an executable path that names a relative location.
///
/// Bare names are allowed and later resolved through the API process's `PATH`.
/// A value containing a path separator must be absolute, so `./script` and
/// `bin/script` are configuration errors rather than accidental `PATH` lookups.
///
/// # Errors
///
/// Returns [`ConfigError::InvalidCommand`] for a relative path.
pub fn validate_executable_path(argv: &[String]) -> Result<(), ConfigError> {
    let Some(executable) = argv.first() else {
        return Ok(());
    };
    if executable.is_empty() {
        return Err(ConfigError::InvalidCommand(
            "executable cannot be empty".to_string(),
        ));
    }
    let has_separator = executable.chars().any(std::path::is_separator);
    if has_separator && !Path::new(executable).is_absolute() {
        return Err(ConfigError::InvalidCommand(format!(
            "executable {executable:?} contains a path separator but is not absolute"
        )));
    }
    Ok(())
}

/// The lane an implicit capture should land in under the shared settings.
///
/// The app, the HTTP API and the CLI's direct path all resolve capture routing
/// through [`Config::capture_destination`], so auto-file semantics cannot drift
/// between entry points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureDestination {
    /// The lane to file into, or `None` for the inbox.
    pub section_id: Option<SectionId>,
    /// A configured default that no longer names a live section.
    ///
    /// Callers that own the shared configuration clear it; every caller ignores
    /// it and captures into the inbox.
    pub stale_default: Option<SectionId>,
}

/// Reader body text size.
///
/// The three steps are deliberately coarse: the reader persists one of them,
/// and the native view maps each to a concrete point size. `S`/`M`/`L` are the
/// stored values so an existing config stays readable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReaderFontSize {
    /// Small.
    #[serde(rename = "s")]
    Small,
    /// Medium (the default).
    #[serde(rename = "m")]
    #[default]
    Medium,
    /// Large.
    #[serde(rename = "l")]
    Large,
}

impl ReaderFontSize {
    /// Every step, smallest first.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];

    /// The short control label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Medium => "M",
            Self::Large => "L",
        }
    }

    /// The next larger step, saturated at `Large`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Small => Self::Medium,
            Self::Medium | Self::Large => Self::Large,
        }
    }

    /// The next smaller step, saturated at `Small`.
    #[must_use]
    pub const fn previous(self) -> Self {
        match self {
            Self::Small | Self::Medium => Self::Small,
            Self::Large => Self::Medium,
        }
    }

    /// The reader body size in points.
    #[must_use]
    pub const fn points(self) -> f32 {
        match self {
            Self::Small => 14.0,
            Self::Medium => 17.0,
            Self::Large => 20.0,
        }
    }
}

/// Reader measure (line width).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReaderLineWidth {
    /// Narrow.
    #[serde(rename = "narrow")]
    Narrow,
    /// Medium (the default).
    #[serde(rename = "medium")]
    #[default]
    Medium,
    /// Wide.
    #[serde(rename = "wide")]
    Wide,
}

impl ReaderLineWidth {
    /// Every step, narrowest first.
    pub const ALL: [Self; 3] = [Self::Narrow, Self::Medium, Self::Wide];

    /// The control label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Narrow => "Narrow",
            Self::Medium => "Medium",
            Self::Wide => "Wide",
        }
    }

    /// The next wider step, saturated at `Wide`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Narrow => Self::Medium,
            Self::Medium | Self::Wide => Self::Wide,
        }
    }

    /// The next narrower step, saturated at `Narrow`.
    #[must_use]
    pub const fn previous(self) -> Self {
        match self {
            Self::Narrow | Self::Medium => Self::Narrow,
            Self::Wide => Self::Medium,
        }
    }

    /// The reader column width in points.
    #[must_use]
    pub const fn points(self) -> f32 {
        match self {
            Self::Narrow => 560.0,
            Self::Medium => 680.0,
            Self::Wide => 820.0,
        }
    }
}

/// User-visible configuration shared by the desktop app, API and CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)] // Independent on/off preferences, not a state machine.
pub struct Config {
    /// Loopback port the API binds (requires a restart to change).
    pub port: u16,
    /// File captures in the last-used lane instead of the inbox.
    pub auto_file_captures: bool,
    /// Last lane used for a successful assignment, consulted by auto-file.
    pub default_section_id: Option<SectionId>,
    /// Chrome extension origins approved through pairing.
    pub paired_origins: Vec<String>,
    /// Direct argv commands keyed by section id.
    pub section_commands: BTreeMap<String, CommandSpec>,
    /// Let MCP clients accept or dismiss review decisions.
    ///
    /// The default MCP surface only reads and proposes. Setting this to `true`
    /// adds `accept_suggestion`, `accept_verdict` and `dismiss_verdict`.
    pub allow_review_actions: bool,
    /// Offline reader body text size.
    #[serde(default)]
    pub reader_font_size: ReaderFontSize,
    /// Offline reader column width.
    #[serde(default)]
    pub reader_line_width: ReaderLineWidth,
    /// Let the desktop app read calendar free/busy to suggest the moment.
    ///
    /// Off by default; only the desktop app reads it, and only start/end times
    /// ever leave the calendar helper.
    #[serde(default)]
    pub calendar_awareness: bool,
    /// The desktop Bench's one-time explainer has been dismissed.
    #[serde(default)]
    pub bench_guide_seen: bool,
    /// The time budget the iPhone widget ranks for when the app gives none.
    #[serde(default = "default_widget_minutes")]
    pub widget_minutes: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: Channel::current().default_port(),
            auto_file_captures: false,
            default_section_id: None,
            paired_origins: Vec::new(),
            section_commands: BTreeMap::new(),
            allow_review_actions: false,
            reader_font_size: ReaderFontSize::Medium,
            reader_line_width: ReaderLineWidth::Medium,
            calendar_awareness: false,
            bench_guide_seen: false,
            widget_minutes: DEFAULT_WIDGET_MINUTES,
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
            Ok(bytes) => {
                let config: Self = serde_json::from_slice(&bytes)?;
                config.validate()?;
                Ok(config)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::create_default(home),
            Err(error) => Err(ConfigError::Io(error)),
        }
    }

    /// Check that every configured section command names a section id and a
    /// non-empty executable without NUL bytes.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::InvalidCommand`] for a malformed key or argv.
    pub fn validate(&self) -> Result<(), ConfigError> {
        for (section, spec) in &self.section_commands {
            let Ok(parsed) = SectionId::from_str(section) else {
                return Err(ConfigError::InvalidCommand(format!(
                    "section key {section:?} is not a section id"
                )));
            };
            if parsed.to_string() != *section {
                return Err(ConfigError::InvalidCommand(format!(
                    "section key {section:?} is not canonical"
                )));
            }
            spec.validate(section)?;
        }
        Ok(())
    }

    /// Validate the executable locations of every configured command.
    ///
    /// Loading deliberately skips this check so a config written elsewhere with
    /// a bare command name still opens; saving and triggering enforce it.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::InvalidCommand`] for a relative path.
    pub fn validate_command_paths(&self) -> Result<(), ConfigError> {
        for spec in self.section_commands.values() {
            validate_executable_path(&spec.refresh)?;
            validate_executable_path(&spec.audit)?;
        }
        Ok(())
    }

    /// Create the default file without replacing a file another entry point just won,
    /// then re-read the winner so concurrent first starts agree on one configuration.
    fn create_default(home: &Path) -> Result<Self, ConfigError> {
        let config = Self::default();
        let bytes = serde_json::to_vec_pretty(&config)?;
        if write_new_atomic(&Self::path(home), &bytes, 0o600)? {
            return Ok(config);
        }
        let bytes = fs::read(Self::path(home))?;
        let config: Self = serde_json::from_slice(&bytes)?;
        config.validate()?;
        Ok(config)
    }

    /// Atomically write the configuration to `home`.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Io`] when the data directory or temporary file cannot be
    /// written, or [`ConfigError::InvalidConfig`] when the document cannot be encoded.
    pub fn save(&self, home: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        self.validate_command_paths()?;
        let bytes = serde_json::to_vec_pretty(self)?;
        write_atomic(&Self::path(home), &bytes, 0o600)
    }

    /// Resolve where an implicit capture belongs.
    ///
    /// Auto-file is honoured only when it is enabled *and* the remembered lane
    /// still exists. With auto-file off, or no default lane, the capture lands in
    /// the inbox. A remembered lane that has disappeared is reported as
    /// [`CaptureDestination::stale_default`] so the owner of the configuration can
    /// clear it without changing the capture's destination.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the section lookup fails.
    pub fn capture_destination(&self, store: &Store) -> Result<CaptureDestination, StoreError> {
        if !self.auto_file_captures {
            return Ok(CaptureDestination {
                section_id: None,
                stale_default: None,
            });
        }
        let Some(default_section) = self.default_section_id else {
            return Ok(CaptureDestination {
                section_id: None,
                stale_default: None,
            });
        };
        if store.get_section(default_section)?.is_some() {
            Ok(CaptureDestination {
                section_id: Some(default_section),
                stale_default: None,
            })
        } else {
            Ok(CaptureDestination {
                section_id: None,
                stale_default: Some(default_section),
            })
        }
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
        let path = Self::path(home);
        match fs::read_to_string(&path) {
            Ok(existing) => {
                let token = Self::parse(&existing)?;
                ensure_private(&path)?;
                Ok(token)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let token = Self::generate()?;
                if write_new_atomic(&path, token.0.as_bytes(), 0o600)? {
                    ensure_private(&path)?;
                    Ok(token)
                } else {
                    // Another process won the create race. Return the token that is
                    // actually on disk so every cold start converges on one value.
                    Self::read_winner(&path)
                }
            }
            Err(error) => Err(ConfigError::Io(error)),
        }
    }

    /// Generate and atomically replace the token, returning the new value.
    ///
    /// The caller is responsible for swapping its live token (Task 7); the old value
    /// stops verifying as soon as this succeeds.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Random`] when the random source fails, and
    /// [`ConfigError::Io`] when the file cannot be written privately.
    pub fn rotate(home: &Path) -> Result<Self, ConfigError> {
        let path = Self::path(home);
        let previous = fs::read(&path).ok();
        let token = Self::generate()?;
        token.save(home)?;
        if let Err(error) = ensure_private(&path) {
            // Never leave a replacement on disk when the protected write did not
            // fully succeed: restore the previous value so disk and the live token
            // can still agree after a failure.
            match previous {
                Some(bytes) => {
                    let _ = write_atomic(&path, &bytes, 0o600);
                }
                None => {
                    let _ = fs::remove_file(&path);
                }
            }
            return Err(error);
        }
        Ok(token)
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

    fn read_winner(path: &Path) -> Result<Self, ConfigError> {
        let mut last_error = None;
        for attempt in 0..CREATE_RETRY_ATTEMPTS {
            match fs::read_to_string(path) {
                Ok(existing) => match Self::parse(&existing) {
                    Ok(token) => {
                        ensure_private(path)?;
                        return Ok(token);
                    }
                    Err(error) => last_error = Some(error),
                },
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    last_error = Some(ConfigError::Io(error));
                }
                Err(error) => return Err(ConfigError::Io(error)),
            }
            if attempt + 1 < CREATE_RETRY_ATTEMPTS {
                std::thread::sleep(CREATE_RETRY_DELAY);
            }
        }
        last_error.map_or(Err(ConfigError::InvalidToken), Err)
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
    verify_mode(temporary.path(), mode)?;
    temporary
        .persist(path)
        .map_err(|error| ConfigError::Io(error.error))?;
    Ok(())
}

/// Like [`write_atomic`], but never replaces an existing file.
///
/// Returns `false` when another process won the create race, so the caller can read the
/// winner instead of overwriting it. The temporary file is complete before the
/// no-clobber rename, so a winner is never visible partially written.
fn write_new_atomic(path: &Path, bytes: &[u8], mode: u32) -> Result<bool, ConfigError> {
    let parent = path.parent().ok_or(ConfigError::MissingParent)?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    set_mode(temporary.path(), mode)?;
    verify_mode(temporary.path(), mode)?;
    match temporary.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(ConfigError::Io(error.error)),
    }
}

/// Ensure an existing token file is owner-only, repairing a world-readable mode.
fn ensure_private(path: &Path) -> Result<(), ConfigError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mode = fs::metadata(path)?.permissions().mode() & 0o777;
        if mode != 0o600 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            let repaired = fs::metadata(path)?.permissions().mode() & 0o777;
            if repaired != 0o600 {
                return Err(ConfigError::InsecureTokenPermissions(repaired));
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// Check the mode on the temporary file before it becomes visible under `path`.
fn verify_mode(path: &Path, expected: u32) -> Result<(), ConfigError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let actual = fs::metadata(path)?.permissions().mode() & 0o777;
        if actual != expected {
            return Err(ConfigError::InsecureTokenPermissions(actual));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (path, expected);
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod channel_tests {
    use super::*;

    #[test]
    fn ports_differ_per_channel() {
        assert_eq!(Channel::Stable.default_port(), 8765);
        assert_eq!(Channel::Dev.default_port(), 8766);
    }

    #[test]
    fn parse_defaults_to_stable() {
        assert_eq!(Channel::parse(None), Channel::Stable);
        assert_eq!(Channel::parse(Some("stable")), Channel::Stable);
        assert_eq!(Channel::parse(Some("bogus")), Channel::Stable);
        assert_eq!(Channel::parse(Some("dev")), Channel::Dev);
    }

    #[test]
    fn names_per_channel() {
        assert_eq!(Channel::Stable.display_name(), "Lestuds");
        assert_eq!(Channel::Dev.display_name(), "Lestuds Dev");
        assert_eq!(Channel::Dev.home_dir_name(), "lestuds-dev");
    }
}
