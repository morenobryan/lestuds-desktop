//! Desktop actions over the shared lestuds store.

pub mod app;
pub mod background;
pub mod backup;
pub mod bench_layout;
pub mod calendar;
pub mod controller;
pub mod library;
pub mod pairing_ui;
pub mod reader_document;
pub mod review;
pub mod server;
mod service;
pub mod settings;
pub mod theme;
pub mod theme_swift;
pub mod titlebar;

pub use backup::{BackupClock, BackupService, BackupState, SystemBackupClock};
pub use calendar::{
    CalendarApplied, CalendarOutcome, CalendarSave, CalendarSnapshot, CalendarState,
    CalendarTicket, CalendarToggle, CalendarTrigger, MomentSource, Verdict,
};
pub use controller::{
    external_open_url, focus_toggle_target, medium_label, ActionTicket, Controller, DetailField,
    DetailState, DetailWrite, ExtractionTicket, FocusChange, KeyAction, KeyModifiers,
    ProgressWrite, Refresh, ReviewState, ReviewTab, ReviewTicket, RunNotice, RunUpdate,
    SearchActivation, SearchPalettePhase, SearchPaletteState, Session, View, MAX_EXTRACTION_JOBS,
    SCROLL_DEBOUNCE, SEARCH_DEBOUNCE, SEARCH_PALETTE_HINTS, SNOOZE_WINDOW,
};
pub use library::LibraryStatus;
pub use reader_document::{Block, Inline, ReaderDocument};
pub use review::{ReviewDecision, ReviewService, ReviewSnapshot, SuggestionRow, VerdictRow};
pub use server::{ChangeInbox, HostedApi, PairingInbox, ServerState, StatusWatcher, Wake};
pub use service::{
    BenchRow, BenchSnapshot, DesktopError, DesktopService, DetailSnapshot, ExtractionView,
    ProgressRecorder, ReaderSnapshot, SearchRow, SEARCH_LIMIT,
};
pub use settings::{
    command_key_route, command_kind_label, offline_settings_warning, parse_command_argv, port_note,
    port_saved_notice, remove_origin_help, remove_origin_success_notice, rotate_confirmation,
    rotate_success_notice, CommandField, CommandKeyAction, CommandKeyRoute, CommandSave,
    PortKeyAction, PortNote, SectionCommandRow, SectionCommandsState, SettingsAction,
    SettingsError, SettingsService, SettingsState, SettingsUi,
};
