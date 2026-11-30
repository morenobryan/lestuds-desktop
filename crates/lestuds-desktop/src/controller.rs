//! GPUI-free session state and actions for the desktop study loop.
//!
//! The controller owns the moment, the current bench and inbox snapshots,
//! selection, the reader session and its debounced progress buffer. Views render
//! this state and call the same actions the acceptance test drives, so keyboard
//! routing and selection rules have one implementation.

use std::path::{Path, PathBuf};

use lestuds_core::{
    Bench, Item, ItemId, ItemState, Moment, Place, Section, SectionId, SystemClock,
};
use lestuds_extract::{run_worker, HttpFetcher, WorkerReport};
use lestuds_store::InsertOutcome;
use time::{Duration, OffsetDateTime};

use crate::service::{BenchSnapshot, DesktopError, DesktopService, ProgressBuffer, ReaderSnapshot};

/// Maximum number of due extraction jobs one bounded worker pass may claim.
pub const MAX_EXTRACTION_JOBS: usize = 4;

/// Minimum quiet time before a recorded scroll position is persisted.
pub const SCROLL_DEBOUNCE: Duration = Duration::milliseconds(500);

/// How far a keyboard snooze pushes an item.
pub const SNOOZE_WINDOW: Duration = Duration::hours(24);

/// Which primary screen the session is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The ranked bench.
    Bench,
    /// The inbox capture queue.
    Inbox,
    /// One article in the offline reader.
    Reader,
}

/// A consistent read of every collection the session displays.
#[derive(Debug, Clone, PartialEq)]
pub struct Refresh {
    /// The ranked bench for the session's moment.
    pub bench: BenchSnapshot,
    /// Inbox items, newest update first.
    pub inbox: Vec<Item>,
    /// Every section, in display order.
    pub sections: Vec<Section>,
}

/// One reading-progress write prepared for a background task.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgressWrite {
    /// The article being read.
    pub id: ItemId,
    /// The fraction to persist.
    pub fraction: f64,
    /// The timestamp to record as the write time.
    pub at: OffsetDateTime,
}

struct ReaderState {
    snapshot: ReaderSnapshot,
    progress: ProgressBuffer,
    last_recorded_at: Option<OffsetDateTime>,
}

impl ReaderState {
    const fn new(snapshot: ReaderSnapshot) -> Self {
        Self {
            snapshot,
            progress: ProgressBuffer::new(),
            last_recorded_at: None,
        }
    }
}

/// Session state over the desktop service.
///
/// Actions are synchronous so tests can drive them directly. The native views
/// run the service-facing work they call on a background executor and apply the
/// returned [`Refresh`] on the UI thread.
pub struct Controller {
    home: PathBuf,
    service: DesktopService,
    moment: Moment,
    bench: BenchSnapshot,
    inbox: Vec<Item>,
    sections: Vec<Section>,
    bench_selection: Option<ItemId>,
    inbox_selection: Option<ItemId>,
    view: View,
    reader: Option<ReaderState>,
    url_input: String,
    url_editing: bool,
    error: Option<String>,
    extraction_pending: bool,
    extraction_failed: bool,
}

impl Controller {
    /// Open the shared database and load an initial session snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub fn open(home: &Path) -> Result<Self, DesktopError> {
        let service = DesktopService::open(home)?;
        let mut controller = Self {
            home: home.to_path_buf(),
            service,
            moment: Moment {
                minutes: Some(15),
                place: Place::Desk,
                section: None,
            },
            bench: empty_bench(),
            inbox: Vec::new(),
            sections: Vec::new(),
            bench_selection: None,
            inbox_selection: None,
            view: View::Bench,
            reader: None,
            url_input: String::new(),
            url_editing: false,
            error: None,
            extraction_pending: false,
            extraction_failed: false,
        };
        controller.refresh(OffsetDateTime::now_utc())?;
        Ok(controller)
    }

    /// Read a consistent snapshot from a service without touching session state.
    ///
    /// # Errors
    ///
    /// Returns an error if the bench, inbox or sections cannot be read.
    pub fn collect(
        service: &DesktopService,
        moment: &Moment,
        now: OffsetDateTime,
    ) -> Result<Refresh, DesktopError> {
        Ok(Refresh {
            bench: service.bench(moment, now)?,
            inbox: service.inbox()?,
            sections: service.sections()?,
        })
    }

    /// Run one bounded extraction pass with the real fetcher and clock.
    ///
    /// # Errors
    ///
    /// Returns a worker or storage error if the pass cannot run.
    pub fn extract_with(
        service: &DesktopService,
        max_jobs: usize,
    ) -> Result<WorkerReport, DesktopError> {
        Ok(run_worker(
            service.store(),
            &HttpFetcher,
            &SystemClock,
            max_jobs,
        )?)
    }

    /// The home directory this session uses.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The current moment filters.
    #[must_use]
    pub const fn moment(&self) -> Moment {
        self.moment
    }

    /// The current ranked bench.
    #[must_use]
    pub const fn bench(&self) -> &BenchSnapshot {
        &self.bench
    }

    /// The current inbox rows.
    #[must_use]
    pub fn inbox(&self) -> &[Item] {
        &self.inbox
    }

    /// Every known section.
    #[must_use]
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The current primary screen.
    #[must_use]
    pub const fn view(&self) -> View {
        self.view
    }

    /// The selected item on the bench, if any.
    #[must_use]
    pub const fn selected_bench_id(&self) -> Option<ItemId> {
        self.bench_selection
    }

    /// The selected inbox item, if any.
    #[must_use]
    pub const fn selected_inbox_id(&self) -> Option<ItemId> {
        self.inbox_selection
    }

    /// The selection for the active screen.
    #[must_use]
    pub fn selected_id(&self) -> Option<ItemId> {
        match self.view {
            View::Bench => self.bench_selection,
            View::Inbox => self.inbox_selection,
            View::Reader => self.reader_id(),
        }
    }

    /// The open reader snapshot, if a reader session is active.
    #[must_use]
    pub fn reader(&self) -> Option<&ReaderSnapshot> {
        self.reader.as_ref().map(|reader| &reader.snapshot)
    }

    /// The item currently open in the reader.
    #[must_use]
    pub fn reader_id(&self) -> Option<ItemId> {
        self.reader.as_ref().map(|reader| reader.snapshot.item.id)
    }

    /// The newest progress the reader would resume from.
    #[must_use]
    pub fn reader_progress(&self) -> Option<f64> {
        self.reader
            .as_ref()
            .map(|reader| reader.progress.latest().unwrap_or(reader.snapshot.progress))
    }

    /// Whether any inbox capture still waits for extraction.
    #[must_use]
    pub const fn extraction_pending(&self) -> bool {
        self.extraction_pending
    }

    /// Whether any inbox capture failed extraction.
    #[must_use]
    pub const fn extraction_failed(&self) -> bool {
        self.extraction_failed
    }

    /// The current inline URL field contents.
    #[must_use]
    pub fn url_input(&self) -> &str {
        &self.url_input
    }

    /// Whether the URL field has an editing session.
    #[must_use]
    pub const fn url_editing(&self) -> bool {
        self.url_editing
    }

    /// The most recent actionable error, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Clear the error banner.
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Record an error for display.
    pub fn report_error(&mut self, error: &DesktopError) {
        self.error = Some(error.to_string());
    }

    /// Replace session state from a collected snapshot.
    pub fn apply_refresh(&mut self, refresh: Refresh) {
        self.bench = refresh.bench;
        self.inbox = refresh.inbox;
        self.sections = refresh.sections;
        self.ensure_selections();
        self.update_extraction_flags();
    }

    /// Reload bench, inbox and sections through the session's own service.
    ///
    /// # Errors
    ///
    /// Returns an error if a snapshot cannot be read.
    pub fn refresh(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        match Self::collect(&self.service, &self.moment, now) {
            Ok(refresh) => {
                self.apply_refresh(refresh);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Capture a URL into the inbox and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::capture`] or a refresh error.
    pub fn capture(
        &mut self,
        url: &str,
        now: OffsetDateTime,
    ) -> Result<InsertOutcome, DesktopError> {
        let result = self.service.capture(url, now);
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                self.report_error(&error);
                return Err(error);
            }
        };
        self.finish_capture(now)?;
        Ok(outcome)
    }

    /// Apply a capture performed by a background task.
    pub fn apply_capture(&mut self, refresh: Refresh) {
        self.url_input.clear();
        self.url_editing = false;
        self.apply_refresh(refresh);
    }

    fn finish_capture(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.url_input.clear();
        self.url_editing = false;
        self.refresh(now)
    }

    /// Run one bounded extraction pass and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns a worker, storage or refresh error.
    pub fn extract_pending(&mut self, now: OffsetDateTime) -> Result<WorkerReport, DesktopError> {
        let result = Self::extract_with(&self.service, MAX_EXTRACTION_JOBS);
        let report = match result {
            Ok(report) => report,
            Err(error) => {
                self.report_error(&error);
                return Err(error);
            }
        };
        self.refresh(now)?;
        Ok(report)
    }

    /// Move an inbox item into a section lane and refresh.
    ///
    /// # Errors
    ///
    /// Returns a triage or refresh error.
    pub fn triage(
        &mut self,
        id: ItemId,
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let old_index = self.inbox_index(id);
        let result = self.service.triage(id, section, estimate, now);
        if let Err(error) = result {
            self.report_error(&error);
            return Err(error);
        }
        self.refresh(now)?;
        self.select_inbox_successor(old_index);
        Ok(())
    }

    /// Apply a triage performed by a background task.
    pub fn apply_triage(&mut self, refresh: Refresh, removed: ItemId) {
        let old_index = self.inbox_index(removed);
        self.apply_refresh(refresh);
        self.select_inbox_successor(old_index);
    }

    /// Change the available-minutes filter and refresh.
    ///
    /// # Errors
    ///
    /// Returns a refresh error.
    pub fn set_minutes(
        &mut self,
        minutes: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.moment.minutes = minutes;
        self.refresh(now)
    }

    /// Change the place filter and refresh.
    ///
    /// # Errors
    ///
    /// Returns a refresh error.
    pub fn set_place(&mut self, place: Place, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.moment.place = place;
        self.refresh(now)
    }

    /// Change the section filter and refresh.
    ///
    /// # Errors
    ///
    /// Returns a refresh error.
    pub fn set_section(
        &mut self,
        section: Option<SectionId>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.moment.section = section;
        self.refresh(now)
    }

    /// Cycle the section filter through `all` and each known section.
    ///
    /// # Errors
    ///
    /// Returns a refresh error.
    pub fn cycle_section(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let mut options: Vec<Option<SectionId>> = vec![None];
        options.extend(self.sections.iter().map(|section| Some(section.id)));
        let current = options
            .iter()
            .position(|option| *option == self.moment.section)
            .unwrap_or(0);
        let next_index = (current + 1) % options.len();
        let next = options.get(next_index).copied().flatten();
        self.set_section(next, now)
    }

    /// Move the selection to the next row on the active screen.
    pub fn select_next(&mut self) {
        let ids = self.active_ids();
        if ids.is_empty() {
            return;
        }
        let current = self
            .selected_id()
            .and_then(|id| ids.iter().position(|c| *c == id));
        let next_index = current.map_or(0, |index| (index + 1) % ids.len());
        self.assign_selection(ids.get(next_index).copied());
    }

    /// Move the selection to the previous row on the active screen.
    pub fn select_prev(&mut self) {
        let ids = self.active_ids();
        if ids.is_empty() {
            return;
        }
        let last = ids.len().saturating_sub(1);
        let current = self
            .selected_id()
            .and_then(|id| ids.iter().position(|c| *c == id));
        let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
        self.assign_selection(ids.get(previous).copied());
    }

    /// Open the selected bench item in the offline reader.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSelection`] without a bench selection, the same
    /// errors as [`DesktopService::open_article`], or a refresh error.
    pub fn open_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(id) = self.bench_selection else {
            return Err(DesktopError::NoSelection);
        };
        let result = self.service.open_article(id, now);
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.report_error(&error);
                return Err(error);
            }
        };
        self.reader = Some(ReaderState::new(snapshot));
        self.view = View::Reader;
        self.refresh(now)
    }

    /// Apply an article opened by a background task.
    pub fn apply_open(&mut self, snapshot: ReaderSnapshot, refresh: Refresh) {
        self.reader = Some(ReaderState::new(snapshot));
        self.view = View::Reader;
        self.apply_refresh(refresh);
    }

    /// Record the newest scroll fraction without writing it yet.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::InvalidProgress`] for non-finite fractions.
    pub fn record_scroll(
        &mut self,
        fraction: f64,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(());
        };
        match reader.progress.record(fraction) {
            Ok(()) => {
                reader.last_recorded_at = Some(now);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Flush a recorded scroll fraction once the debounce has elapsed.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::save_progress`].
    pub fn tick(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(());
        };
        let Some(last) = reader.last_recorded_at else {
            return Ok(());
        };
        if now - last < SCROLL_DEBOUNCE {
            return Ok(());
        }
        reader.last_recorded_at = None;
        let id = reader.snapshot.item.id;
        match reader.progress.flush(&self.service, id, now) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Take a due progress write for a background task.
    #[must_use]
    pub fn take_tick_write(&mut self, now: OffsetDateTime) -> Option<ProgressWrite> {
        let reader = self.reader.as_mut()?;
        let last = reader.last_recorded_at?;
        if now - last < SCROLL_DEBOUNCE {
            return None;
        }
        reader.last_recorded_at = None;
        let fraction = reader.progress.take_due()?;
        Some(ProgressWrite {
            id: reader.snapshot.item.id,
            fraction,
            at: now,
        })
    }

    /// Confirm that a background progress write succeeded.
    pub fn confirm_progress(&mut self, write: &ProgressWrite) {
        if let Some(reader) = self.reader.as_mut() {
            if reader.snapshot.item.id == write.id {
                reader.progress.confirm(write.fraction);
            }
        }
    }

    /// Put a failed background progress write back in the pending set.
    pub fn cancel_progress(&mut self, write: &ProgressWrite) {
        if let Some(reader) = self.reader.as_mut() {
            if reader.snapshot.item.id == write.id {
                reader.progress.cancel(write.fraction);
            }
        }
    }

    /// Close the reader, flushing its newest recorded progress.
    ///
    /// # Errors
    ///
    /// Returns a progress-write or refresh error.
    pub fn close_reader(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(mut reader) = self.reader.take() else {
            return Ok(());
        };
        reader.progress.close();
        let flush = reader
            .progress
            .flush(&self.service, reader.snapshot.item.id, now);
        self.view = View::Bench;
        if let Err(error) = flush {
            self.report_error(&error);
            return Err(error);
        }
        self.refresh(now)
    }

    /// Close the reader and return any final progress write for a background task.
    #[must_use]
    pub fn begin_close_reader(&mut self, now: OffsetDateTime) -> Option<ProgressWrite> {
        let mut reader = self.reader.take()?;
        reader.progress.close();
        self.view = View::Bench;
        let latest = reader.progress.latest()?;
        reader.progress.take_due()?;
        Some(ProgressWrite {
            id: reader.snapshot.item.id,
            fraction: latest,
            at: now,
        })
    }

    /// Mark the selected bench or reader item done.
    ///
    /// # Errors
    ///
    /// Returns a progress, completion or refresh error.
    pub fn complete_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        match self.view {
            View::Reader => {
                let Some(mut reader) = self.reader.take() else {
                    return Ok(());
                };
                let id = reader.snapshot.item.id;
                reader.progress.close();
                let flush = reader
                    .progress
                    .flush(&self.service, reader.snapshot.item.id, now);
                self.view = View::Bench;
                if let Err(error) = flush {
                    self.report_error(&error);
                    return Err(error);
                }
                let old_index = self.bench_index(id);
                let result = self.service.complete(id, now);
                if let Err(error) = result {
                    self.report_error(&error);
                    return Err(error);
                }
                self.refresh(now)?;
                self.select_bench_successor(old_index);
                Ok(())
            }
            View::Bench => {
                let Some(id) = self.bench_selection else {
                    return Err(DesktopError::NoSelection);
                };
                let old_index = self.bench_index(id);
                let result = self.service.complete(id, now);
                if let Err(error) = result {
                    self.report_error(&error);
                    return Err(error);
                }
                self.refresh(now)?;
                self.select_bench_successor(old_index);
                Ok(())
            }
            View::Inbox => Ok(()),
        }
    }

    /// Apply a completion performed by a background task.
    pub fn apply_complete(&mut self, refresh: Refresh, old_index: Option<usize>) {
        self.apply_refresh(refresh);
        self.select_bench_successor(old_index);
    }

    /// Hide the selected bench or reader item for a day.
    ///
    /// # Errors
    ///
    /// Returns a progress, snooze or refresh error.
    pub fn snooze_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let until = now + SNOOZE_WINDOW;
        match self.view {
            View::Reader => {
                let Some(mut reader) = self.reader.take() else {
                    return Ok(());
                };
                let id = reader.snapshot.item.id;
                reader.progress.close();
                let flush = reader
                    .progress
                    .flush(&self.service, reader.snapshot.item.id, now);
                self.view = View::Bench;
                if let Err(error) = flush {
                    self.report_error(&error);
                    return Err(error);
                }
                let old_index = self.bench_index(id);
                let result = self.service.snooze(id, until, now);
                if let Err(error) = result {
                    self.report_error(&error);
                    return Err(error);
                }
                self.refresh(now)?;
                self.select_bench_successor(old_index);
                Ok(())
            }
            View::Bench => {
                let Some(id) = self.bench_selection else {
                    return Err(DesktopError::NoSelection);
                };
                let old_index = self.bench_index(id);
                let result = self.service.snooze(id, until, now);
                if let Err(error) = result {
                    self.report_error(&error);
                    return Err(error);
                }
                self.refresh(now)?;
                self.select_bench_successor(old_index);
                Ok(())
            }
            View::Inbox => Ok(()),
        }
    }

    /// Apply a snooze performed by a background task.
    pub fn apply_snooze(&mut self, refresh: Refresh, old_index: Option<usize>) {
        self.apply_refresh(refresh);
        self.select_bench_successor(old_index);
    }

    /// Switch screens without touching the database.
    pub fn set_view(&mut self, view: View) {
        self.view = view;
        self.ensure_selections();
    }

    /// Select a bench row by stable id, if it is on the current bench.
    pub fn select_bench(&mut self, id: ItemId) {
        if self
            .bench
            .bench
            .entries
            .iter()
            .any(|entry| entry.item_id == id)
        {
            self.bench_selection = Some(id);
        }
    }

    /// Select an inbox row by stable id, if it is still in the inbox.
    pub fn select_inbox(&mut self, id: ItemId) {
        if self.inbox.iter().any(|item| item.id == id) {
            self.inbox_selection = Some(id);
        }
    }

    /// The current bench position of an item.
    #[must_use]
    pub fn bench_position(&self, id: ItemId) -> Option<usize> {
        self.bench_index(id)
    }

    /// Begin editing the inline URL field.
    pub fn begin_url_edit(&mut self) {
        self.url_editing = true;
        self.error = None;
    }

    /// Discard the inline URL field and stop editing.
    pub fn cancel_url_edit(&mut self) {
        self.url_input.clear();
        self.url_editing = false;
    }

    /// Handle a key in either an editable field or the bench.
    ///
    /// Editing suppresses every bench shortcut: printable keys edit the URL,
    /// backspace deletes, Enter captures and Escape cancels. When not editing,
    /// returns whether the key was a session shortcut.
    pub fn handle_key(&mut self, key: &str, editing: bool, now: OffsetDateTime) -> bool {
        if editing {
            self.edit_key(key, now);
            return true;
        }
        self.shortcut_key(key, now)
    }

    fn edit_key(&mut self, key: &str, now: OffsetDateTime) {
        match normalized_key(key) {
            "enter" | "Enter" => {
                let url = self.url_input.trim().to_owned();
                if url.is_empty() {
                    self.url_editing = false;
                    return;
                }
                let _ = self.capture(&url, now);
            }
            "escape" | "Escape" => {
                self.url_input.clear();
                self.url_editing = false;
            }
            "backspace" | "Backspace" => {
                self.url_input.pop();
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if !character.is_control() {
                        self.url_input.push(character);
                    }
                }
            }
        }
    }

    fn shortcut_key(&mut self, key: &str, now: OffsetDateTime) -> bool {
        match normalized_key(key).to_ascii_lowercase().as_str() {
            "1" => {
                let _ = self.set_minutes(Some(5), now);
                true
            }
            "2" => {
                let _ = self.set_minutes(Some(15), now);
                true
            }
            "3" => {
                let _ = self.set_minutes(Some(30), now);
                true
            }
            "4" => {
                let _ = self.set_minutes(None, now);
                true
            }
            "d" => {
                let _ = self.set_place(Place::Desk, now);
                true
            }
            "p" => {
                let _ = self.set_place(Place::Phone, now);
                true
            }
            "b" => {
                let _ = self.set_place(Place::Bed, now);
                true
            }
            "j" | "down" => {
                self.select_next();
                true
            }
            "k" | "up" => {
                self.select_prev();
                true
            }
            "enter" => {
                if self.view == View::Bench {
                    let _ = self.open_selected(now);
                    true
                } else {
                    false
                }
            }
            "x" => {
                if matches!(self.view, View::Bench | View::Reader) {
                    let _ = self.complete_selected(now);
                    true
                } else {
                    false
                }
            }
            "s" => {
                if matches!(self.view, View::Bench | View::Reader) {
                    let _ = self.snooze_selected(now);
                    true
                } else {
                    false
                }
            }
            "/" => {
                let _ = self.cycle_section(now);
                true
            }
            "i" => {
                self.set_view(View::Inbox);
                true
            }
            "escape" => {
                if self.view == View::Reader {
                    let _ = self.close_reader(now);
                } else {
                    self.set_view(View::Bench);
                }
                true
            }
            _ => false,
        }
    }

    fn active_ids(&self) -> Vec<ItemId> {
        match self.view {
            View::Bench => self
                .bench
                .bench
                .entries
                .iter()
                .map(|entry| entry.item_id)
                .collect(),
            View::Inbox => self.inbox.iter().map(|item| item.id).collect(),
            View::Reader => Vec::new(),
        }
    }

    const fn assign_selection(&mut self, id: Option<ItemId>) {
        match self.view {
            View::Bench => self.bench_selection = id,
            View::Inbox => self.inbox_selection = id,
            View::Reader => {}
        }
    }

    fn ensure_selections(&mut self) {
        let bench_valid = self.bench_selection.is_some_and(|id| {
            self.bench
                .bench
                .entries
                .iter()
                .any(|entry| entry.item_id == id)
        });
        if !bench_valid {
            self.bench_selection = self.bench.bench.entries.first().map(|entry| entry.item_id);
        }

        let inbox_valid = self
            .inbox_selection
            .is_some_and(|id| self.inbox.iter().any(|item| item.id == id));
        if !inbox_valid {
            self.inbox_selection = self.inbox.first().map(|item| item.id);
        }
    }

    fn update_extraction_flags(&mut self) {
        self.extraction_pending = self
            .inbox
            .iter()
            .any(|item| item.extraction_status == lestuds_core::ExtractionStatus::Pending);
        self.extraction_failed = self
            .inbox
            .iter()
            .any(|item| item.extraction_status == lestuds_core::ExtractionStatus::Failed);
    }

    fn bench_index(&self, id: ItemId) -> Option<usize> {
        self.bench
            .bench
            .entries
            .iter()
            .position(|entry| entry.item_id == id)
    }

    fn inbox_index(&self, id: ItemId) -> Option<usize> {
        self.inbox.iter().position(|item| item.id == id)
    }

    fn select_bench_successor(&mut self, old_index: Option<usize>) {
        let Some(index) = old_index else {
            self.ensure_selections();
            return;
        };
        let entries = &self.bench.bench.entries;
        self.bench_selection = entries
            .get(index)
            .or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| entries.get(previous))
            })
            .map(|entry| entry.item_id);
        if self.bench_selection.is_none() {
            self.ensure_selections();
        }
    }

    fn select_inbox_successor(&mut self, old_index: Option<usize>) {
        let Some(index) = old_index else {
            self.ensure_selections();
            return;
        };
        self.inbox_selection = self
            .inbox
            .get(index)
            .or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| self.inbox.get(previous))
            })
            .map(|item| item.id);
        if self.inbox_selection.is_none() {
            self.ensure_selections();
        }
    }

    /// The item state of a bench row, for display and assertions.
    #[must_use]
    pub fn bench_item_state(&self, id: ItemId) -> Option<ItemState> {
        self.bench.row(id).map(|row| row.state)
    }
}

/// Map the key characters GPUI reports for control keys onto action names.
fn normalized_key(key: &str) -> &str {
    match key {
        "\n" | "\r" => "enter",
        "\u{7f}" => "backspace",
        other => other,
    }
}

fn empty_bench() -> BenchSnapshot {
    BenchSnapshot {
        bench: Bench {
            entries: Vec::new(),
            excluded_by_place: 0,
            snoozed: 0,
        },
        rows: std::collections::HashMap::new(),
    }
}
