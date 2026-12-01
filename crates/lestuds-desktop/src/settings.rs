//! GPUI-free connection and capture settings.
//!
//! [`SettingsState`] is the snapshot the native view renders. It deliberately holds
//! only the last four characters of the bearer token, so the full secret never
//! enters the render state or a debug log. [`SettingsService`] performs the actual
//! config and token I/O; the view calls it from the background executor so no disk
//! write happens on the render thread. Every mutation takes the API's shared
//! [`ConfigLock`], so a settings save cannot overwrite a concurrent pairing approval
//! or capture default.
//!
//! M3 assumes one process writes `config.json`. When this app is not serving, a
//! separately running `lestuds serve` has its own in-memory token and config
//! snapshot; [`offline_settings_warning`] tells the user that changes here cannot
//! reach that process until it restarts.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use lestuds_api::{
    remove_paired_origin, rotate_token as rotate_shared_token,
    set_auto_file as set_shared_auto_file, set_port as set_shared_port, update_config, ConfigLock,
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

    /// The configuration could not be read or parsed.
    #[error("could not load settings")]
    Load(#[source] ConfigError),

    /// The configuration or token file could not be saved.
    #[error("could not save settings")]
    Save(#[source] ConfigError),
}

/// Which settings action owns a completion.
///
/// A completion resets only the control that action owns; an unrelated refresh or
/// auto-file save must not cancel an in-progress port edit or rotate confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    /// A plain refresh or initial load.
    Refresh,
    /// Saving the port editor.
    Port,
    /// Rotating the token.
    Rotate,
    /// Removing a paired origin.
    RemoveOrigin,
    /// Toggling auto-file.
    AutoFile,
    /// Copying the token; the clipboard write itself stays native.
    Copy,
}

/// The next action the port editor wants the shell to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortKeyAction {
    /// The key only edited the text.
    None,
    /// Enter parsed a valid port.
    Save(u16),
    /// Enter parsed no valid port; the error is already in the UI state.
    Invalid,
    /// Escape cancelled the edit.
    Cancel,
}

/// What the port note should say for the current server state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortNote {
    /// The running server already bound this port.
    RunningSame,
    /// The configured port differs from the running one.
    RestartRequired,
    /// The app is not serving; a restart may not help until the port is fixed.
    Unavailable,
}

/// The interactive settings state, independent of GPUI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsUi {
    /// The newest redacted snapshot, if loaded.
    pub state: Option<SettingsState>,
    /// The port field contents while editing.
    pub port_input: String,
    /// Whether the port field has focus/editing.
    pub port_editing: bool,
    /// Whether the rotate confirmation is showing.
    pub confirm_rotate: bool,
    /// A non-error hint.
    pub notice: Option<String>,
    /// The newest error.
    pub error: Option<String>,
}

impl SettingsUi {
    /// Start editing the configured port.
    pub fn begin_port_edit(&mut self) {
        self.port_input = self
            .state
            .as_ref()
            .map_or_else(String::new, |state| state.port.to_string());
        self.port_editing = true;
        self.error = None;
    }

    /// Discard the edit and restore the configured port.
    pub fn cancel_port_edit(&mut self) {
        self.port_editing = false;
        if let Some(state) = &self.state {
            self.port_input = state.port.to_string();
        }
    }

    /// Apply one key to the port editor without touching GPUI.
    pub fn port_key(&mut self, key: &str) -> PortKeyAction {
        if !self.port_editing {
            return PortKeyAction::None;
        }
        match key.to_ascii_lowercase().as_str() {
            "enter" | "\n" | "\r" => match self.port_input.trim().parse::<u16>() {
                Ok(port) if port > 0 => PortKeyAction::Save(port),
                _ => {
                    self.notice = None;
                    self.error = Some("port must be between 1 and 65535".to_owned());
                    PortKeyAction::Invalid
                }
            },
            "escape" => {
                self.cancel_port_edit();
                PortKeyAction::Cancel
            }
            "backspace" | "\u{7f}" => {
                self.port_input.pop();
                PortKeyAction::None
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if character.is_ascii_digit() && self.port_input.len() < 5 {
                        self.port_input.push(character);
                    }
                }
                PortKeyAction::None
            }
        }
    }

    /// Show the rotate confirmation.
    pub const fn request_rotate(&mut self) {
        self.confirm_rotate = true;
    }

    /// Hide the rotate confirmation.
    pub const fn cancel_rotate(&mut self) {
        self.confirm_rotate = false;
    }

    /// The value an auto-file toggle should save, if a snapshot is loaded.
    #[must_use]
    pub fn auto_file_target(&self) -> Option<bool> {
        self.state.as_ref().map(|state| !state.auto_file)
    }

    /// The origin to remove, but only when it is still present.
    #[must_use]
    pub fn remove_origin_target(&self, origin: &str) -> Option<String> {
        self.state.as_ref().and_then(|state| {
            state
                .paired_origins
                .iter()
                .any(|paired| paired == origin)
                .then(|| origin.to_owned())
        })
    }

    /// Whether the Copy action has a loaded snapshot to copy from.
    #[must_use]
    pub const fn can_copy(&self) -> bool {
        self.state.is_some()
    }

    /// Apply a successful settings snapshot for one action.
    pub fn apply_success(
        &mut self,
        action: SettingsAction,
        state: SettingsState,
        notice: Option<&str>,
    ) {
        self.state = Some(state);
        self.error = None;
        if let Some(notice) = notice {
            self.notice = Some(notice.to_owned());
        }
        match action {
            SettingsAction::Port => {
                self.port_editing = false;
                if let Some(state) = &self.state {
                    self.port_input = state.port.to_string();
                }
            }
            SettingsAction::Rotate => self.confirm_rotate = false,
            SettingsAction::Refresh
            | SettingsAction::RemoveOrigin
            | SettingsAction::AutoFile
            | SettingsAction::Copy => {}
        }
    }

    /// Apply a successful clipboard copy, which has no new config snapshot.
    pub fn apply_copy_success(&mut self, notice: &str) {
        self.error = None;
        self.notice = Some(notice.to_owned());
    }

    /// Record a failure and clear any stale success banner.
    pub fn apply_failure(&mut self, message: impl Into<String>) {
        self.notice = None;
        self.error = Some(message.into());
    }
}

/// The note shown beside the port field.
#[must_use]
pub const fn port_note(configured: u16, bound: Option<u16>) -> PortNote {
    match bound {
        Some(bound) if bound == configured => PortNote::RunningSame,
        Some(_) => PortNote::RestartRequired,
        None => PortNote::Unavailable,
    }
}

/// The notice shown after a successful port save.
#[must_use]
pub const fn port_saved_notice(configured: u16, bound: Option<u16>) -> &'static str {
    match bound {
        Some(bound) if bound == configured => {
            "Port saved. The running server already uses this port."
        }
        Some(_) => "Port saved. Restart lestuds to apply the new port; it must be free.",
        None => "Port saved. The API is unavailable; restart lestuds after fixing the port.",
    }
}

/// The warning shown when the app is not serving the API.
///
/// A separate `lestuds serve` process has its own in-memory token and config
/// snapshot, so editing settings in this app cannot change that process until it
/// restarts. M3 assumes one process writes config.
#[must_use]
pub const fn offline_settings_warning(serving: bool) -> Option<&'static str> {
    if serving {
        None
    } else {
        Some(
            "This app is not serving the API. Settings writes (port, auto-file, Rotate, Remove origin) only change this process's config; a separately running `lestuds serve` keeps its old token, origins and capture settings until it restarts. M3 assumes one process writes config.json.",
        )
    }
}

/// The confirmation copy for token rotation in the current process state.
#[must_use]
pub const fn rotate_confirmation(serving: bool) -> &'static str {
    if serving {
        "Rotate the token? Extensions using the old token must pair again."
    } else {
        "Rotate this process's token? A separate `lestuds serve` keeps the old token until it \
         restarts; extensions re-pair only after that server sees the new token."
    }
}

/// The help copy beside the paired-origin list.
#[must_use]
pub const fn remove_origin_help(serving: bool) -> &'static str {
    if serving {
        "Remove an origin to revoke its access in this running app."
    } else {
        "Remove an origin here only changes the config on disk; a separate `lestuds serve` keeps \
         its old origins until it restarts."
    }
}

/// The success notice after rotation, scoped to this process when not serving.
#[must_use]
pub const fn rotate_success_notice(serving: bool) -> &'static str {
    if serving {
        "Token rotated. Extensions using the old token must pair again."
    } else {
        "Token rotated for this process. A separate `lestuds serve` keeps its old token until it \
         restarts."
    }
}

/// The success notice after removing an origin, scoped to this process when not serving.
#[must_use]
pub const fn remove_origin_success_notice(serving: bool) -> &'static str {
    if serving {
        "Browser access removed from this running app."
    } else {
        "Origin removed from the config. A separate `lestuds serve` keeps its old origins until \
         it restarts."
    }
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
            let loaded = Config::load(&self.home).map_err(SettingsError::Load)?;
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

    /// Remember `section` as the last-used lane after a successful triage.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn remember_default_section(&self, section: SectionId) -> Result<(), SettingsError> {
        update_config(&self.home, &self.config, &self.config_lock, |config| {
            config.default_section_id = Some(section);
        })
        .await
        .map_err(SettingsError::Save)?;
        Ok(())
    }

    /// Blocking version of [`SettingsService::remember_default_section`].
    ///
    /// The synchronous controller only. This must not be called from inside an
    /// async runtime task because `tokio`'s blocking lock panics there.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub fn remember_default_section_blocking(
        &self,
        section: SectionId,
    ) -> Result<(), SettingsError> {
        let _guard = self.config_lock.blocking_lock();
        let mut next = self.config.blocking_read().clone();
        if next.default_section_id == Some(section) {
            return Ok(());
        }
        next.default_section_id = Some(section);
        next.save(&self.home).map_err(SettingsError::Save)?;
        *self.config.blocking_write() = next;
        Ok(())
    }

    /// The full token for the explicit Copy action.
    ///
    /// This never enters [`SettingsState`]; callers should write it to the clipboard
    /// and drop it without logging.
    pub async fn token_for_clipboard(&self) -> String {
        self.token.read().await.expose().to_owned()
    }

    /// Whether a restart would actually change the bound port.
    ///
    /// An unavailable API reports `false`: a restart alone does not make a
    /// conflicted or invalid port work, so the view must ask the user to fix it.
    #[must_use]
    pub const fn port_requires_restart(configured: u16, bound: Option<u16>) -> bool {
        matches!(bound, Some(bound) if bound != configured)
    }

    /// The data directory this service edits.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }
}
