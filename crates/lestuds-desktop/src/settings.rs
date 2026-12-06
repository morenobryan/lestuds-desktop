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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lestuds_api::{
    remove_paired_origin, rotate_token as rotate_shared_token,
    set_auto_file as set_shared_auto_file, set_port as set_shared_port, update_config, ConfigLock,
};
use lestuds_core::{Section, SectionId};
use lestuds_store::config::{
    validate_executable_path, CommandSpec, Config, ConfigError, ReaderFontSize, ReaderLineWidth,
    Token,
};
use lestuds_store::RunKind;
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

    /// A section command is malformed, for example a relative executable path.
    #[error("invalid section command: {0}")]
    InvalidCommand(String),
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
    /// Saving reader typography; the controller owns the live values.
    ReaderTypography,
    /// Toggling calendar awareness.
    Calendar,
    /// Copying the token; the clipboard write itself stays native.
    Copy,
}

impl SettingsAction {
    /// Whether completing this action rebuilds the section-command editor.
    ///
    /// Only a plain refresh reloads the stored argv; every other completion
    /// must leave a half-edited command alone.
    #[must_use]
    pub const fn rebuilds_command_editor(self) -> bool {
        matches!(self, Self::Refresh)
    }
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
    /// The per-section refresh/audit editor.
    pub section_commands: SectionCommandsState,
}

impl SettingsUi {
    /// Start editing the configured port.
    pub fn begin_port_edit(&mut self) {
        self.section_commands.cancel_edit();
        self.port_input = self
            .state
            .as_ref()
            .map_or_else(String::new, |state| state.port.to_string());
        self.port_editing = true;
        self.error = None;
    }

    /// Replace the port field's text from a native field.
    ///
    /// Keeps ASCII digits only, at most five, and does nothing unless the port
    /// editor is active.
    pub fn set_port_input(&mut self, text: &str) {
        if !self.port_editing {
            return;
        }
        self.port_input = text.chars().filter(char::is_ascii_digit).take(5).collect();
    }

    /// Focus one section command field, ending any port edit.
    pub fn begin_command_edit(&mut self, field: CommandField) {
        self.port_editing = false;
        self.section_commands.begin_edit(field);
        self.error = None;
    }

    /// Clear both editors; used when Escape leaves the settings fields.
    pub fn cancel_edits(&mut self) {
        self.cancel_port_edit();
        self.section_commands.cancel_edit();
    }

    /// Apply the production save path: replace one field's argv and notice.
    ///
    /// Other sections' unsaved text and the other command kind are untouched.
    pub fn apply_saved_command(
        &mut self,
        field: CommandField,
        argv: Vec<String>,
        notice: impl Into<String>,
    ) {
        self.section_commands.apply_saved(field, argv, notice);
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
            | SettingsAction::ReaderTypography
            | SettingsAction::Calendar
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

/// Whether a Settings notice asks the user to act (restart), so it reads as a warning.
#[must_use]
pub fn notice_needs_action(text: &str) -> bool {
    text == port_saved_notice(0, Some(1)) || text == port_saved_notice(0, None)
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
            "This app is not serving the API. Settings writes (port, auto-file, Rotate, Remove browser) only change this process's config; a separately running `lestuds serve` keeps its old token, browsers and capture settings until it restarts. M3 assumes one process writes config.json.",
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
        "Remove a browser to disconnect it."
    } else {
        "Removing a browser here only changes the config on disk; a separate `lestuds serve` keeps \
         its old browsers until it restarts."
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
        "Browser removed from the config. A separate `lestuds serve` keeps its old browsers until \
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
    /// Direct argv commands keyed by section id.
    pub section_commands: BTreeMap<String, CommandSpec>,
    /// Offline reader body text size.
    pub reader_font_size: ReaderFontSize,
    /// Offline reader column width.
    pub reader_line_width: ReaderLineWidth,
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
            section_commands: config.section_commands.clone(),
            reader_font_size: config.reader_font_size,
            reader_line_width: config.reader_line_width,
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

/// One editable section command field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommandField {
    /// The section the command belongs to.
    pub section: SectionId,
    /// Refresh or audit.
    pub kind: RunKind,
}

/// What the section command editor wants the shell to do with one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKeyAction {
    /// The key only edited the text.
    None,
    /// Enter parsed a field; the shell should save it.
    Save(CommandField),
    /// Escape left the field.
    Cancel,
}

/// How a key event should be routed to the focused command field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKeyRoute {
    /// A plain character key belongs to the field.
    Edit,
    /// Cmd+V should append the clipboard.
    Paste,
    /// Any other modified key is inert.
    Ignore,
}

/// Classify a key event before it reaches the command field.
///
/// Modified keys never edit the text. Cmd+V is the only supported shortcut;
/// other Command, Control or Alt combinations are ignored so they cannot insert
/// letters accidentally.
#[must_use]
pub const fn command_key_route(
    platform: bool,
    control: bool,
    alt: bool,
    key: &str,
) -> CommandKeyRoute {
    if platform && key.eq_ignore_ascii_case("v") {
        CommandKeyRoute::Paste
    } else if platform || control || alt {
        CommandKeyRoute::Ignore
    } else {
        CommandKeyRoute::Edit
    }
}

/// What a Save action should do for one field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandSave {
    /// The text is unchanged; preserve the stored argv without reparsing.
    NoChange,
    /// The text was edited; parse and persist this input.
    Apply(String),
}

/// One section row in the command editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionCommandRow {
    /// The section this row edits.
    pub section: SectionId,
    /// The section's display name.
    pub name: String,
    /// The refresh argv while editing, joined by single spaces.
    pub refresh_input: String,
    /// The audit argv while editing, joined by single spaces.
    pub audit_input: String,
    original_refresh: Vec<String>,
    original_audit: Vec<String>,
    /// The original display text of `original_refresh`, used for dirty checks.
    saved_refresh: String,
    /// The original display text of `original_audit`, used for dirty checks.
    saved_audit: String,
    /// The last error for this row.
    pub error: Option<String>,
    /// The last success notice for this row.
    pub notice: Option<String>,
}

impl SectionCommandRow {
    fn from_spec(section: &Section, spec: Option<&CommandSpec>) -> Self {
        let original_refresh = spec.map_or_else(Vec::new, |spec| spec.refresh.clone());
        let original_audit = spec.map_or_else(Vec::new, |spec| spec.audit.clone());
        let refresh_input = original_refresh.join(" ");
        let audit_input = original_audit.join(" ");
        Self {
            section: section.id,
            name: section.name.clone(),
            saved_refresh: refresh_input.clone(),
            saved_audit: audit_input.clone(),
            refresh_input,
            audit_input,
            original_refresh,
            original_audit,
            error: None,
            notice: None,
        }
    }

    /// The editable text for one command kind.
    #[must_use]
    pub fn input(&self, kind: RunKind) -> &str {
        match kind {
            RunKind::Refresh => &self.refresh_input,
            RunKind::Audit => &self.audit_input,
        }
    }

    const fn input_mut(&mut self, kind: RunKind) -> &mut String {
        match kind {
            RunKind::Refresh => &mut self.refresh_input,
            RunKind::Audit => &mut self.audit_input,
        }
    }

    /// Whether the focused command differs from the saved configuration.
    #[must_use]
    pub fn is_dirty(&self, kind: RunKind) -> bool {
        self.input(kind) != self.saved_input(kind)
    }

    fn saved_input(&self, kind: RunKind) -> &str {
        match kind {
            RunKind::Refresh => &self.saved_refresh,
            RunKind::Audit => &self.saved_audit,
        }
    }

    /// The exact stored argv for one command kind.
    #[must_use]
    pub fn argv(&self, kind: RunKind) -> &[String] {
        match kind {
            RunKind::Refresh => &self.original_refresh,
            RunKind::Audit => &self.original_audit,
        }
    }

    /// Whether the stored argv cannot be shown losslessly in a whitespace field.
    ///
    /// An element containing whitespace or an empty element is ambiguous when
    /// joined by spaces. Such a field is preserved verbatim unless the user edits
    /// the text, so a plain Save cannot corrupt it.
    #[must_use]
    pub fn is_lossy(&self, kind: RunKind) -> bool {
        let argv = self.argv(kind);
        !argv.is_empty()
            && argv
                .iter()
                .any(|argument| argument.is_empty() || argument.chars().any(char::is_whitespace))
    }

    fn apply_argv(&mut self, kind: RunKind, argv: Vec<String>) {
        let display = argv.join(" ");
        match kind {
            RunKind::Refresh => {
                self.original_refresh = argv;
                self.saved_refresh.clone_from(&display);
            }
            RunKind::Audit => {
                self.original_audit = argv;
                self.saved_audit.clone_from(&display);
            }
        }
        *self.input_mut(kind) = display;
    }

    /// Whether either command differs from the saved configuration.
    #[must_use]
    pub fn has_unsaved(&self) -> bool {
        self.is_dirty(RunKind::Refresh) || self.is_dirty(RunKind::Audit)
    }
}

/// The GPUI-free editor for per-section refresh and audit commands.
///
/// The fields hold space-separated argv text. Parsing splits on whitespace only,
/// because the commands run directly without a shell: quotes and backslashes are
/// ordinary characters, and there is no escaping. Saving and validation happen in
/// [`SettingsService`] under the shared [`ConfigLock`]; this type only edits text,
/// tracks focus and unsaved changes, and records per-row feedback.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SectionCommandsState {
    rows: Vec<SectionCommandRow>,
    active: Option<CommandField>,
}

impl SectionCommandsState {
    /// Build the editor from the live sections and the stored command map.
    #[must_use]
    pub fn from_commands(sections: &[Section], commands: &BTreeMap<String, CommandSpec>) -> Self {
        Self {
            rows: sections
                .iter()
                .map(|section| {
                    SectionCommandRow::from_spec(section, commands.get(&section.id.to_string()))
                })
                .collect(),
            active: None,
        }
    }

    /// The rows in section order.
    #[must_use]
    pub fn rows(&self) -> &[SectionCommandRow] {
        &self.rows
    }

    /// One section's row.
    #[must_use]
    pub fn row(&self, section: SectionId) -> Option<&SectionCommandRow> {
        self.rows.iter().find(|row| row.section == section)
    }

    fn row_mut(&mut self, section: SectionId) -> Option<&mut SectionCommandRow> {
        self.rows.iter_mut().find(|row| row.section == section)
    }

    /// The field that currently owns keyboard input.
    #[must_use]
    pub const fn active(&self) -> Option<CommandField> {
        self.active
    }

    /// Focus one field, keeping every unsaved edit in place.
    pub fn begin_edit(&mut self, field: CommandField) {
        if let Some(row) = self.row_mut(field.section) {
            row.error = None;
            row.notice = None;
            self.active = Some(field);
        }
    }

    /// Leave the focused field without discarding its text.
    pub const fn cancel_edit(&mut self) {
        self.active = None;
    }

    /// The text of one field, or `None` when the section is not listed.
    #[must_use]
    pub fn input_for(&self, field: CommandField) -> Option<&str> {
        self.row(field.section).map(|row| row.input(field.kind))
    }

    /// Replace one field's text, for paste or explicit clears.
    pub fn set_input(&mut self, field: CommandField, text: &str) {
        if let Some(row) = self.row_mut(field.section) {
            text.clone_into(row.input_mut(field.kind));
            row.error = None;
        }
    }

    /// Apply one key to the focused field.
    pub fn input_key(&mut self, key: &str) -> CommandKeyAction {
        let Some(field) = self.active else {
            return CommandKeyAction::None;
        };
        let normalized = key.to_ascii_lowercase();
        match normalized.as_str() {
            "enter" | "\n" | "\r" => CommandKeyAction::Save(field),
            "escape" => {
                self.active = None;
                CommandKeyAction::Cancel
            }
            "backspace" | "\u{7f}" => {
                if let Some(row) = self.row_mut(field.section) {
                    row.input_mut(field.kind).pop();
                }
                CommandKeyAction::None
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if !character.is_control() {
                        if let Some(row) = self.row_mut(field.section) {
                            row.input_mut(field.kind).push(character);
                        }
                    }
                }
                CommandKeyAction::None
            }
        }
    }

    /// Whether any field differs from its saved configuration.
    #[must_use]
    pub fn has_unsaved(&self) -> bool {
        self.rows.iter().any(SectionCommandRow::has_unsaved)
    }

    /// Decide whether a Save should reparse the text.
    ///
    /// An unchanged field is preserved verbatim, even when its stored argv cannot
    /// be represented losslessly (whitespace inside an element or empty
    /// arguments). That avoids silently rewriting valid configuration.
    #[must_use]
    pub fn save_request(&self, field: CommandField) -> CommandSave {
        self.row(field.section)
            .map_or(CommandSave::NoChange, |row| {
                if row.is_dirty(field.kind) {
                    CommandSave::Apply(row.input(field.kind).to_owned())
                } else {
                    CommandSave::NoChange
                }
            })
    }

    /// Append pasted text to the focused field, dropping control characters.
    pub fn append_text(&mut self, text: &str) {
        let Some(field) = self.active else {
            return;
        };
        if let Some(row) = self.row_mut(field.section) {
            let input = row.input_mut(field.kind);
            for character in text.chars() {
                if !character.is_control() {
                    input.push(character);
                }
            }
            row.error = None;
        }
    }

    /// Record a successful save and end editing for that field.
    pub fn apply_saved(
        &mut self,
        field: CommandField,
        argv: Vec<String>,
        notice: impl Into<String>,
    ) {
        if let Some(row) = self.row_mut(field.section) {
            row.apply_argv(field.kind, argv);
            row.error = None;
            row.notice = Some(notice.into());
        }
        if self.active == Some(field) {
            self.active = None;
        }
    }

    /// Record that a Save was a no-op because the text was unchanged.
    pub fn set_row_notice(&mut self, field: CommandField, message: impl Into<String>) {
        if let Some(row) = self.row_mut(field.section) {
            row.error = None;
            row.notice = Some(message.into());
        }
    }

    /// Record a per-section failure without touching any other row.
    pub fn set_row_error(&mut self, field: CommandField, message: impl Into<String>) {
        if let Some(row) = self.row_mut(field.section) {
            row.error = Some(message.into());
            row.notice = None;
        }
    }
}

/// Parse a command field into direct argv.
///
/// Splitting uses Unicode whitespace only. No shell, quoting or escaping is
/// involved. An empty field returns an empty vector, which clears the command.
/// A bare executable name is allowed and resolved through `PATH`; an executable
/// containing a path separator must be absolute.
///
/// # Errors
///
/// Returns [`SettingsError::InvalidCommand`] for a relative path containing a
/// separator or a NUL byte.
pub fn parse_command_argv(input: &str) -> Result<Vec<String>, SettingsError> {
    let argv: Vec<String> = input.split_whitespace().map(str::to_owned).collect();
    if argv.is_empty() {
        return Ok(argv);
    }
    if argv.iter().any(|argument| argument.contains('\0')) {
        return Err(SettingsError::InvalidCommand(
            "commands cannot contain NUL bytes".to_owned(),
        ));
    }
    validate_executable_path(&argv)
        .map_err(|error| SettingsError::InvalidCommand(error.to_string()))?;
    Ok(argv)
}

/// The human label for a command kind in notices and the view.
#[must_use]
pub const fn command_kind_label(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Refresh => "Refresh",
        RunKind::Audit => "Audit",
    }
}

fn map_command_error(error: ConfigError) -> SettingsError {
    match error {
        ConfigError::InvalidCommand(message) => SettingsError::InvalidCommand(message),
        other => SettingsError::Save(other),
    }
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

    /// Save one section's refresh or audit argv under the shared config lock.
    ///
    /// The input is split on whitespace and validated before any write. Empty
    /// input clears that command; a section whose last command is cleared loses
    /// its map entry. Other sections and unrelated settings are preserved because
    /// the write uses [`update_config`].
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::InvalidCommand`] for a relative executable path
    /// containing a separator, and [`SettingsError::Save`] when the config cannot
    /// be written.
    pub async fn save_section_command(
        &self,
        sections: &[Section],
        field: CommandField,
        input: &str,
    ) -> Result<SectionCommandsState, SettingsError> {
        let key = field.section.to_string();
        let config = self.config.read().await;
        let unchanged = config.section_commands.get(&key).map_or_else(
            || input.trim().is_empty(),
            |spec| match field.kind {
                RunKind::Refresh => spec.refresh.join(" ") == input,
                RunKind::Audit => spec.audit.join(" ") == input,
            },
        );
        if unchanged {
            return Ok(SectionCommandsState::from_commands(
                sections,
                &config.section_commands,
            ));
        }
        drop(config);

        let mut argv = parse_command_argv(input)?;
        let unchanged_in_config = |spec: &CommandSpec| match field.kind {
            RunKind::Refresh => spec.refresh.join(" ") == input,
            RunKind::Audit => spec.audit.join(" ") == input,
        };
        update_config(&self.home, &self.config, &self.config_lock, |config| {
            if let Some(spec) = config.section_commands.get(&key) {
                if unchanged_in_config(spec) {
                    return;
                }
            } else if input.trim().is_empty() {
                return;
            }
            let spec = config.section_commands.entry(key.clone()).or_default();
            match field.kind {
                RunKind::Refresh => spec.refresh = std::mem::take(&mut argv),
                RunKind::Audit => spec.audit = std::mem::take(&mut argv),
            }
            let empty = spec.refresh.is_empty() && spec.audit.is_empty();
            if empty {
                config.section_commands.remove(&key);
            }
        })
        .await
        .map_err(map_command_error)?;
        let config = self.config.read().await;
        Ok(SectionCommandsState::from_commands(
            sections,
            &config.section_commands,
        ))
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

    /// Persist the reader's body text size under the shared config lock.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn set_reader_font_size(
        &self,
        size: ReaderFontSize,
    ) -> Result<SettingsState, SettingsError> {
        update_config(&self.home, &self.config, &self.config_lock, |config| {
            config.reader_font_size = size;
        })
        .await
        .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// Persist the reader's column width under the shared config lock.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn set_reader_line_width(
        &self,
        width: ReaderLineWidth,
    ) -> Result<SettingsState, SettingsError> {
        update_config(&self.home, &self.config, &self.config_lock, |config| {
            config.reader_line_width = width;
        })
        .await
        .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// Persist the calendar-awareness opt-in under the shared config lock.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn set_calendar_awareness(
        &self,
        enabled: bool,
    ) -> Result<SettingsState, SettingsError> {
        update_config(&self.home, &self.config, &self.config_lock, |config| {
            config.calendar_awareness = enabled;
        })
        .await
        .map_err(SettingsError::Save)?;
        Ok(self.snapshot().await)
    }

    /// Persist that the Bench explainer was dismissed, under the shared config lock.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError::Save`] when the config cannot be written.
    pub async fn set_bench_guide_seen(&self) -> Result<SettingsState, SettingsError> {
        update_config(&self.home, &self.config, &self.config_lock, |config| {
            config.bench_guide_seen = true;
        })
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
