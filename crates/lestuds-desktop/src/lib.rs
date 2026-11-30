//! Desktop actions over the shared lestuds store.

pub mod reader_document;
mod service;

pub use reader_document::{Block, Inline, ReaderDocument};
pub use service::{
    BenchRow, BenchSnapshot, DesktopError, DesktopService, ProgressRecorder, ReaderSnapshot,
};
