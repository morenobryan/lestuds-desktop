//! Desktop actions over the shared lestuds store.

pub mod controller;
pub mod reader_document;
mod service;

pub use controller::{
    Controller, ProgressWrite, Refresh, View, MAX_EXTRACTION_JOBS, SCROLL_DEBOUNCE, SNOOZE_WINDOW,
};
pub use reader_document::{Block, Inline, ReaderDocument};
pub use service::{
    BenchRow, BenchSnapshot, DesktopError, DesktopService, ProgressRecorder, ReaderSnapshot,
};
