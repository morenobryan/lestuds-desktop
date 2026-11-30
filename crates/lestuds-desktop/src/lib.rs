//! Desktop actions over the shared lestuds store.

pub mod background;
pub mod controller;
pub mod pairing_ui;
pub mod reader_document;
pub mod server;
mod service;

pub use controller::{
    ActionTicket, Controller, ExtractionTicket, KeyAction, KeyModifiers, ProgressWrite, Refresh,
    View, MAX_EXTRACTION_JOBS, SCROLL_DEBOUNCE, SNOOZE_WINDOW,
};
pub use reader_document::{Block, Inline, ReaderDocument};
pub use server::{ChangeInbox, HostedApi, PairingInbox, ServerState};
pub use service::{
    BenchRow, BenchSnapshot, DesktopError, DesktopService, ExtractionView, ProgressRecorder,
    ReaderSnapshot,
};
