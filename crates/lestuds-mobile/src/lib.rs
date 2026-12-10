//! The iPhone app's Rust core.
//!
//! [`MobileCore::call`] runs one [`Request`] and returns one [`Response`]; there is no
//! pushed view state. Swift owns navigation and fetches what each screen needs. Rust
//! owns the data, the rules and every label. The core is built on
//! `lestuds_desktop::DesktopService`, the service layer the Mac app uses, and on the
//! Mac's label functions, so both apps word things the same.
//!
//! A worker thread runs the extraction jobs this device enqueued and calls the change
//! callback after each one, so screens fetch again.
//!
//! Every call is blocking: Swift calls from a background actor, never the main thread.
//! Every failure is a [`Response::Error`]; nothing panics across the boundary.
//!
//! # Data home and shared directory
//!
//! [`MobileCore::open`] takes two directories. The data home is the app's private Application
//! Support folder: only the app opens SQLite, and a database lock inside the App Group
//! container gets the app killed when iOS suspends it (0xdead10cc). The shared directory is the
//! App Group container, which holds only what the extensions read or write.
//!
//! ```text
//! <data_home>/lestuds.db       SQLite (plus -wal and -shm)
//! <data_home>/config.json      reader settings and local preferences
//! <shared>/captures/*.json     share extension drop box (format in `captures.rs`)
//! <shared>/widget.json         the widget snapshot (format in `captures.rs`)
//! ```
//!
//! A library an earlier build left in the shared directory moves to the data home on the first
//! open (see `migrate.rs`).

mod captures;
mod command;
mod dto;
mod error;
mod labels;
mod migrate;
mod notify;
mod protocol;
mod query;
mod undo;
mod worker;

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use lestuds_desktop::DesktopService;
use time::OffsetDateTime;

pub use dto::{
    BenchCounts, BenchRow, BenchView, DetailActions, EstimatePreset, Extraction, FooterAction,
    InboxView, ItemDetail, ItemRow, KindOption, LaneChip, LaneCounts, LaneInfo, LaneItemsView,
    LibraryView, MetadataLine, MinutesOption, MomentView, PlaceOption, PlacePolicyView,
    ReaderOption, ReaderSettings, ReaderView, SearchResult, SearchView, SettingsView, SnippetPart,
    SnoozeOption, WidgetFile, WidgetRow,
};
pub use error::MobileError;
pub use notify::ChangeCallback;
pub use protocol::{
    Direction, Done, IngestFailure, IngestReport, IngestedItem, PlaceArg, Request, Response,
    SnoozePreset, StatusArg, UndoInfo,
};

use notify::Notifier;
use undo::UndoLog;
use worker::Worker;

/// The open core. It is `Send + Sync`; concurrent calls are fine.
pub struct MobileCore {
    pub(crate) home: PathBuf,
    pub(crate) shared: PathBuf,
    pub(crate) service: DesktopService,
    pub(crate) undo: Mutex<UndoLog>,
    notifier: Arc<Notifier>,
    worker: Mutex<Option<Worker>>,
}

impl MobileCore {
    /// Open (and migrate) the database in `data_home`, creating both directories first, and
    /// start the extraction worker. `shared` is where the share extension's captures and the
    /// widget snapshot live; a library found there moves to `data_home` once. `on_change` runs on the worker's thread, or on the caller's
    /// when a sync call applies records; it must be quick and must not call
    /// [`MobileCore::close`].
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created or the database cannot be
    /// opened or migrated.
    pub fn open(
        data_home: PathBuf,
        shared: PathBuf,
        on_change: ChangeCallback,
    ) -> Result<Self, MobileError> {
        std::fs::create_dir_all(&data_home)?;
        std::fs::create_dir_all(&shared)?;
        migrate::from_shared(&shared, &data_home);
        let service = DesktopService::open(&data_home)?;
        let notifier = Arc::new(Notifier::new(on_change));
        let worker = Worker::start(Arc::clone(service.store()), Arc::clone(&notifier));
        Ok(Self {
            home: data_home,
            shared,
            service,
            undo: Mutex::new(UndoLog::default()),
            notifier,
            worker: Mutex::new(Some(worker)),
        })
    }

    /// The private data home (database and config).
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The shared directory (captures and the widget snapshot).
    #[must_use]
    pub fn shared(&self) -> &Path {
        &self.shared
    }

    /// Run one request. Never panics: a panic inside becomes a [`Response::Error`].
    #[must_use]
    pub fn call(&self, request: Request) -> Response {
        catch_unwind(AssertUnwindSafe(|| self.dispatch(request)))
            .unwrap_or_else(|_| Response::error("internal error"))
    }

    /// Run one request given as JSON and answer as JSON (what the C ABI forwards).
    #[must_use]
    pub fn call_json(&self, request: &str) -> String {
        let response = match serde_json::from_str::<Request>(request) {
            Ok(request) => self.call(request),
            Err(error) => Response::error(format!("invalid request: {error}")),
        };
        serde_json::to_string(&response).unwrap_or_else(|_| {
            r#"{"type":"error","message":"the response could not be encoded"}"#.to_owned()
        })
    }

    /// Stop the worker and the callback, then release the database. Waits at most three
    /// seconds for a job in flight. No callback runs after this returns.
    pub fn close(self) {
        drop(self);
    }

    /// Wake the worker, after a command queued extraction work.
    pub(crate) fn wake_worker(&self) {
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            worker.wake();
        }
    }

    /// The app went to the background (`false`) or came back (`true`).
    pub(crate) fn set_active(&self, active: bool) {
        if let Some(worker) = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            worker.set_active(active);
        }
    }

    /// Tell the host that data changed outside its own calls.
    pub(crate) fn notify_changed(&self) {
        self.notifier.fire();
    }

    pub(crate) fn now() -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }

    fn dispatch(&self, request: Request) -> Response {
        match self.handle(request) {
            Ok(response) => response,
            Err(error) => Response::error(error.to_string()),
        }
    }
}

impl Drop for MobileCore {
    fn drop(&mut self) {
        self.notifier.disarm();
        let worker = self
            .worker
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut worker) = worker {
            worker.stop();
        }
    }
}

#[cfg(test)]
mod tests;
