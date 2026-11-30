//! GPUI-free connection and capture settings.
//!
//! [`SettingsState`] is the snapshot the native view renders. It deliberately holds
//! only the last four characters of the bearer token, so the full secret never
//! enters the render state or a debug log. [`SettingsService`] performs the actual
//! config and token I/O; the view calls it from the background executor so no disk
//! write happens on the render thread. Every mutation takes the API's shared
//! [`ConfigLock`], so a settings save cannot overwrite a concurrent pairing approval
//! or capture default.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lestuds_api::{
    remove_paired_origin, rotate_token as rotate_shared_token,
    set_auto_file as set_shared_auto_file, set_port as set_shared_port, ConfigLock,
};
use lestuds_core::SectionId;
use lestuds_store::config::{Config, ConfigError, Token};
use thiserror::Error;
use tokio::sync::RwLock;

/// Number of trailing token characters exposed in a settings snapshot.
pub const TOKEN_TAIL_CHARS: usize = 4;

/// Failures from a settings action.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// The port must be in `1..=65535`; zero asks the OS for an ephemeral port,
    /// which is useful for tests but not a user-selectable setting.
    #[error("port must be between 1 and 65535")]
    InvalidPort,

    /// Token rotation also invalidates the extension, so the UI must ask first.
    #[error("token rotation requires confirmation")]
    ConfirmationRequired,

    /// The configuration or token file could not be read or saved.
    #[error("could not save settings")]
    Save(#[source] ConfigError),
}

/// The connection and capture settings the native view renders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsState {
    /// The configured loopback port. A change requires an app restart.
    pub port: u16,
    /// The last [`TOKEN_TAIL_CHARS`] characters of the bearer token.
    pub token_tail: String,
    /// Approved `chrome-extension://` origins.
    pub paired_origins: Vec<String>,
    /// Whether captures file into the last-used lane.
    pub auto_file: bool,
    /// The last lane a capture was assigned to, if any.
    pub default_section: Option<SectionId>,
}

impl SettingsState {
    /// Build a snapshot, exposing only the token tail.
    #[must_use]
    pub fn from_config(config: &Config, token: &str) -> Self {
        Self {
            port: config.port,
            token_tail: token_tail(token),
            paired_origins: config.paired_origins.clone(),
            auto_file: config.auto_file_captures,
            default_section: config.default_section_id,
        }
    }
}

/// The last four token characters, without allocating the full secret into state.
#[must_use]
pub fn token_tail(token: &str) -> String {
    let mut tail: Vec<char> = token.chars().rev().take(TOKEN_TAIL_CHARS).collect();
    tail.reverse();
    tail.into_iter().collect()
}

/// The I/O surface behind the settings view.
///
/// Cloneable so a GPUI task can move it to the background executor. All methods
/// finish their disk work before returning; the render thread only applies the
/// resulting [`SettingsState`].
#[derive(Clone)]
pub struct SettingsService {
    home: PathBuf,
    config: Arc<RwLock<Config>>,
    token: Arc<RwLock<Token>>,
    config_lock: ConfigLock,
}

impl SettingsService {
    /// Create a service over the same live config, token and mutation lock as the API.
    #[must_use]
    pub const fn new(
        home: PathBuf,
        config: Arc<RwLock<Config>>,
        token: Arc<RwLock<Token>>,
        config_lock: ConfigLock,
    ) -> Self {
        Self {
            home,
            config,
            token,
            config_lock,
        }
    }

    /// The shared config mutation lock, exposed for host wiring and tests.
    #[must_use]
    pub fn config_lock(&self) -> ConfigLock {
        Arc::clone(&self.config_lock)
    }

    /// Read the current live configuration into a redacted snapshot.
    pub async fn snapshot(&self) -> SettingsState {
        let config = self.config.read().await;
        let token = self.token.read().await;
        SettingsState::from_config(&config, token.expose())
    }

    /// Re-read `config.json` from disk under the mutation lock.
    ///
    /// Used when returning to the settings screen, so an external edit is visible.
    /// An invalid file is reported and the live configuration is left unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the file cannot be read or parsed.
    pub async fn refresh(&self) -> Result<SettingsState, SettingsError> {
        {
            let _guard = self.config_lock.lock().await;
            let loaded = Config::load(&self.home).map_err(SettingsError::Save)?;
            *self.config.write().await = loaded;
        }
        Ok(self.snapshot().await)
    }

    /// Persist a new port. The view shows a restart note; binding does not change.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::InvalidPort`] for zero and
    /// [`SettingsError::Save`] when the config cannot be written.
    pub async fn set_port(&self, port: u16) -> Result<SettingsState, SettingsError> {
        if port == 0 {
            return Err(SettingsError::InvalidPort);
        }
        set_shared_port(&self.home, &self.config, &self.config_lock, port)
            .await
            .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// Rotate the bearer token after explicit confirmation.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::ConfirmationRequired`] unless `confirmed` is true,
    /// and [`SettingsError::Save`] when the new token cannot be written.
    pub async fn rotate_token(&self, confirmed: bool) -> Result<SettingsState, SettingsError> {
        if !confirmed {
            return Err(SettingsError::ConfirmationRequired);
        }
        rotate_shared_token(&self.home, &self.token, &self.config_lock)
            .await
            .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// Remove one paired origin, revoking that extension's CORS access.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn remove_origin(&self, origin: &str) -> Result<SettingsState, SettingsError> {
        remove_paired_origin(&self.home, &self.config, &self.config_lock, origin)
            .await
            .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// Persist the auto-file capture toggle.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn set_auto_file(&self, enabled: bool) -> Result<SettingsState, SettingsError> {
        set_shared_auto_file(&self.home, &self.config, &self.config_lock, enabled)
            .await
            .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// The full token for the explicit Copy action.
    ///
    /// This never enters [`SettingsState`]; callers should write it to the clipboard
    /// and drop it without logging.
    pub async fn token_for_clipboard(&self) -> String {
        self.token.read().await.expose().to_owned()
    }

    /// Whether a configured port differs from the port the live API bound.
    #[must_use]
    pub const fn port_requires_restart(configured: u16, bound: Option<u16>) -> bool {
        match bound {
            Some(bound) => configured != bound,
            None => true,
        }
    }

    /// The data directory this service edits.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }
}
