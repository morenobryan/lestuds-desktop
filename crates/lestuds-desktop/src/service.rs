use std::collections::HashMap;
use std::path::Path;

use lestuds_core::{
    canonicalize, compose, Bench, Item, ItemError, ItemId, ItemState, Medium, Moment, NewItem,
    PlacePolicy, Section, SectionId, UrlError, UuidGen,
};
use lestuds_store::{paths, InsertOutcome, ItemFilter, Store, StoreError};
use thiserror::Error;
use time::OffsetDateTime;

use crate::reader_document::ReaderDocument;

/// A failure while opening the desktop store or applying an action.
#[derive(Debug, Error)]
pub enum DesktopError {
    /// The capture URL is invalid or unsupported.
    #[error(transparent)]
    Url(#[from] UrlError),
    /// The background extraction worker failed.
    #[error(transparent)]
    Worker(#[from] lestuds_extract::WorkerError),
    /// The action needs a selected item, but none is selected.
    #[error("no item is selected")]
    NoSelection,
    /// The capture could not be constructed.
    #[error(transparent)]
    Item(#[from] ItemError),
    /// The action could not be completed in the shared database.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The requested item does not exist.
    #[error("item not found")]
    ItemNotFound,
    /// The reader only renders articles.
    #[error("cannot open a {0:?} item in the reader")]
    UnsupportedMedium(Medium),
    /// The item cannot be opened from its current lifecycle state.
    #[error("cannot open an item in the {0:?} state")]
    OpenNotAllowed(ItemState),
    /// Reading progress was not a finite number.
    #[error("reading progress must be finite")]
    InvalidProgress,
    /// Progress cannot be saved in the item's current lifecycle state.
    #[error("cannot save progress for an item in the {0:?} state")]
    ProgressNotAllowed(ItemState),
}

/// Everything the reader needs to display one article offline.
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderSnapshot {
    /// The current item row after the open transition.
    pub item: Item,
    /// The inert native document converted from stored HTML.
    pub document: ReaderDocument,
    /// Persisted reading progress in `[0.0, 1.0]`.
    pub progress: f64,
    /// Whether the store had extracted HTML/text for this item.
    pub has_content: bool,
}

/// The display fields for one item on the bench.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchRow {
    /// Display title.
    pub title: String,
    /// The item's medium.
    pub medium: Medium,
    /// The section name, when the section is still available.
    pub section_name: Option<String>,
    /// Estimated minutes, if known.
    pub est_minutes: Option<u32>,
    /// Reading progress in `[0.0, 1.0]`.
    pub progress: f64,
    /// A free-form position hint, such as a page number.
    pub position_hint: Option<String>,
    /// Current lifecycle state.
    pub state: ItemState,
}

/// The ranked bench plus display rows for its entries.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchSnapshot {
    /// The core ranking result; `bench.entries` is the ordering authority.
    pub bench: Bench,
    /// Display rows keyed by item id.
    pub rows: HashMap<ItemId, BenchRow>,
}

impl BenchSnapshot {
    /// Return the display row for an item on the bench.
    #[must_use]
    pub fn row(&self, id: ItemId) -> Option<&BenchRow> {
        self.rows.get(&id)
    }
}

/// The desktop interface to the shared SQLite store.
///
/// These methods are synchronous and should be called off the UI thread.
pub struct DesktopService {
    store: Store,
}

impl DesktopService {
    /// Open and migrate the same database that the CLI uses in `home`.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or migrated.
    pub fn open(home: &Path) -> Result<Self, DesktopError> {
        let mut store = Store::open(&paths::database_path(home))?;
        store.migrate()?;
        Ok(Self { store })
    }

    /// Save an article to the inbox and enqueue extraction without running it.
    ///
    /// # Errors
    ///
    /// Returns an error if the URL is unsupported or the capture cannot be saved.
    pub fn capture(&self, url: &str, now: OffsetDateTime) -> Result<InsertOutcome, DesktopError> {
        let canonical = canonicalize(url)?;
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some(url.to_owned()),
                title: canonical.url,
                medium: Medium::Article,
                section_id: None,
                est_minutes: None,
            },
            now,
        )?;
        Ok(self.store.insert_capture(&item, true)?)
    }

    /// List inbox items, newest update first.
    ///
    /// # Errors
    ///
    /// Returns an error if the inbox cannot be read.
    pub fn inbox(&self) -> Result<Vec<Item>, DesktopError> {
        self.items_in_state(ItemState::Inbox)
    }

    /// List every section in display order.
    ///
    /// # Errors
    ///
    /// Returns an error if the sections cannot be read.
    pub fn sections(&self) -> Result<Vec<Section>, DesktopError> {
        Ok(self.store.list_sections()?)
    }

    /// The underlying store, for callers in this crate that run the worker.
    pub(crate) const fn store(&self) -> &Store {
        &self.store
    }

    /// Compose the bench for `moment` from every queued and reading item.
    ///
    /// Ordering is delegated to [`lestuds_core::compose`]; this method only
    /// loads the full eligible set and attaches display fields. Items are read
    /// page by page so store pagination never truncates the ranking input.
    ///
    /// # Errors
    ///
    /// Returns an error if the items or sections cannot be read.
    pub fn bench(
        &self,
        moment: &Moment,
        now: OffsetDateTime,
    ) -> Result<BenchSnapshot, DesktopError> {
        let mut items = self.items_in_state(ItemState::Queued)?;
        items.extend(self.items_in_state(ItemState::Reading)?);
        let sections = self.store.list_sections()?;

        let by_id: HashMap<ItemId, &Item> = items.iter().map(|item| (item.id, item)).collect();
        let section_names: HashMap<SectionId, &str> = sections
            .iter()
            .map(|section| (section.id, section.name.as_str()))
            .collect();
        let bench = compose(&items, &sections, moment, now, &PlacePolicy::default());

        let rows: HashMap<ItemId, BenchRow> = bench
            .entries
            .iter()
            .filter_map(|entry| {
                let item = by_id.get(&entry.item_id)?;
                let section_name = item
                    .section_id
                    .and_then(|id| section_names.get(&id))
                    .map(|name| (*name).to_owned());
                Some((
                    entry.item_id,
                    BenchRow {
                        title: item.title.clone(),
                        medium: item.medium,
                        section_name,
                        est_minutes: item.est_minutes,
                        progress: item.progress,
                        position_hint: item.position_hint.clone(),
                        state: item.state,
                    },
                ))
            })
            .collect();

        Ok(BenchSnapshot { bench, rows })
    }

    /// Mark a queued or reading item complete.
    ///
    /// # Errors
    ///
    /// Returns an error if the item is missing, cannot be completed from its
    /// current state, or cannot be written.
    pub fn complete(&self, id: ItemId, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.store.complete_item(id, now)?;
        Ok(())
    }

    /// Hide a queued or reading item from the bench until `until`.
    ///
    /// # Errors
    ///
    /// Returns an error if the item is missing, is not queued or reading, or
    /// cannot be written.
    pub fn snooze(
        &self,
        id: ItemId,
        until: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.store.snooze_item(id, until, now)?;
        Ok(())
    }

    /// Open a saved article for offline reading.
    ///
    /// Opening a queued article moves it to reading through the core state
    /// rules; opening an already-reading article only refreshes its
    /// last-opened time. The returned document is built from stored HTML, so no
    /// network request or browser execution is involved. Missing content is
    /// reported through [`ReaderSnapshot::has_content`] rather than failing the
    /// open, so the reader can show that extraction is still pending.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::ItemNotFound`] if the item is missing,
    /// [`DesktopError::UnsupportedMedium`] for anything but an article,
    /// [`DesktopError::OpenNotAllowed`] for inbox, done or archived items, or a
    /// store error if the item or content cannot be read or written.
    pub fn open_article(
        &self,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<ReaderSnapshot, DesktopError> {
        let item = self.store.get_item(id)?.ok_or(DesktopError::ItemNotFound)?;
        if item.medium != Medium::Article {
            return Err(DesktopError::UnsupportedMedium(item.medium));
        }
        if !matches!(item.state, ItemState::Queued | ItemState::Reading) {
            return Err(DesktopError::OpenNotAllowed(item.state));
        }

        let item = self.store.open_item(id, now).map_err(|error| match error {
            StoreError::NotFound => DesktopError::ItemNotFound,
            StoreError::OpenNotAllowed(state) => DesktopError::OpenNotAllowed(state),
            other => DesktopError::Store(other),
        })?;

        let content = self.store.get_content(id)?;
        let (document, has_content) = match content {
            Some(content) => (
                ReaderDocument::from_stored_html(&content.html, &content.text),
                true,
            ),
            None => (ReaderDocument::from_stored_html("", ""), false),
        };

        Ok(ReaderSnapshot {
            progress: item.progress,
            item,
            document,
            has_content,
        })
    }

    /// Persist reading progress for an item.
    ///
    /// Non-finite input is rejected; finite input is clamped to `[0.0, 1.0]`.
    /// Only the progress and update timestamp are written, so concurrent edits
    /// to other fields survive. Done and archived items are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::InvalidProgress`] for non-finite input,
    /// [`DesktopError::ItemNotFound`] if the item is missing,
    /// [`DesktopError::ProgressNotAllowed`] for done or archived items, or a
    /// store error if the write fails.
    pub fn save_progress(
        &self,
        id: ItemId,
        fraction: f64,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        if !fraction.is_finite() {
            return Err(DesktopError::InvalidProgress);
        }
        self.store
            .set_progress(id, fraction, now)
            .map_err(|error| match error {
                StoreError::NotFound => DesktopError::ItemNotFound,
                StoreError::InvalidProgress => DesktopError::InvalidProgress,
                StoreError::ProgressNotAllowed(state) => DesktopError::ProgressNotAllowed(state),
                other => DesktopError::Store(other),
            })
    }

    /// Create a session-scoped recorder that batches scroll progress writes.
    ///
    /// [`ProgressRecorder::record`] keeps the newest emitted fraction without
    /// touching the database; [`ProgressRecorder::flush`] persists it. Flushing
    /// always writes the newest recorded value, so a late debounce callback
    /// cannot restore an older fraction after a newer flush, and a close flush
    /// persists the final value even when the debounce never fired.
    #[must_use]
    pub const fn progress_recorder(&self, id: ItemId) -> ProgressRecorder<'_> {
        ProgressRecorder {
            service: self,
            id,
            buffer: ProgressBuffer::new(),
        }
    }

    /// Move an inbox item to the tail of a section, creating the section if needed.
    ///
    /// # Errors
    ///
    /// Returns an error if the item is not in the inbox or the store cannot triage it.
    pub fn triage(
        &self,
        id: ItemId,
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.store
            .triage_item(&id.to_string(), section, estimate, &UuidGen, now)?;
        Ok(())
    }

    /// Read every item in `state`, walking the store's keyset pages.
    fn items_in_state(&self, state: ItemState) -> Result<Vec<Item>, DesktopError> {
        let mut filter = ItemFilter {
            state: Some(state),
            ..ItemFilter::default()
        };
        let mut items = Vec::new();
        loop {
            let page = self.store.list_items(&filter)?;
            items.extend(page.items);
            let Some(next) = page.next else {
                return Ok(items);
            };
            filter.cursor = Some(next);
        }
    }
}

/// Shared state for debounced reading-progress writes.
///
/// The buffer distinguishes the newest emitted fraction from the fraction last
/// persisted and the fraction currently being written by a background task. A
/// debounce timer can therefore fire late without writing an older value over a
/// newer flush, and the reader can flush once when it closes to persist a final
/// scroll event whose debounce never ran.
#[derive(Debug, Default)]
pub struct ProgressBuffer {
    latest: Option<f64>,
    flushed: Option<f64>,
    inflight: Option<f64>,
    closed: bool,
}

impl ProgressBuffer {
    pub const fn new() -> Self {
        Self {
            latest: None,
            flushed: None,
            inflight: None,
            closed: false,
        }
    }

    pub const fn record(&mut self, fraction: f64) -> Result<(), DesktopError> {
        if self.closed {
            return Ok(());
        }
        if !fraction.is_finite() {
            return Err(DesktopError::InvalidProgress);
        }
        self.latest = Some(fraction.clamp(0.0, 1.0));
        Ok(())
    }

    pub const fn close(&mut self) {
        self.closed = true;
    }

    pub const fn latest(&self) -> Option<f64> {
        self.latest
    }

    /// Take the newest unpersisted fraction for a background write.
    ///
    /// The fraction is marked in flight so a second tick cannot start an
    /// overlapping write with the same value.
    pub fn take_due(&mut self) -> Option<f64> {
        let fraction = self.latest?;
        if self.flushed == Some(fraction) || self.inflight == Some(fraction) {
            return None;
        }
        self.inflight = Some(fraction);
        Some(fraction)
    }

    pub fn confirm(&mut self, fraction: f64) {
        self.flushed = Some(fraction);
        if self.inflight == Some(fraction) {
            self.inflight = None;
        }
    }

    pub fn cancel(&mut self, fraction: f64) {
        if self.inflight == Some(fraction) {
            self.inflight = None;
        }
    }

    pub fn flush(
        &mut self,
        service: &DesktopService,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(fraction) = self.latest else {
            return Ok(());
        };
        if self.flushed == Some(fraction) {
            return Ok(());
        }
        service.save_progress(id, fraction, now)?;
        self.flushed = Some(fraction);
        if self.inflight == Some(fraction) {
            self.inflight = None;
        }
        Ok(())
    }
}

/// A session-scoped buffer for debounced reading-progress writes.
///
/// The recorder distinguishes the newest emitted fraction from the fraction
/// last persisted. A debounce timer can therefore fire late without writing an
/// older value over a newer flush, and the reader can flush once when it closes
/// to persist a final scroll event whose debounce never ran.
pub struct ProgressRecorder<'a> {
    service: &'a DesktopService,
    id: ItemId,
    buffer: ProgressBuffer,
}

impl std::fmt::Debug for ProgressRecorder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProgressRecorder")
            .field("id", &self.id)
            .field("latest", &self.buffer.latest)
            .field("flushed", &self.buffer.flushed)
            .field("closed", &self.buffer.closed)
            .finish_non_exhaustive()
    }
}

impl ProgressRecorder<'_> {
    /// Record the newest scroll position without writing it yet.
    ///
    /// Finite fractions are clamped to `[0.0, 1.0]`; non-finite values are
    /// rejected and leave the previously recorded fraction untouched. Once the
    /// session is closed, records are ignored so a late debounce cannot move
    /// progress backwards.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::InvalidProgress`] when `fraction` is NaN or
    /// infinite.
    pub const fn record(&mut self, fraction: f64) -> Result<(), DesktopError> {
        self.buffer.record(fraction)
    }

    /// Mark the read session closed.
    ///
    /// Later [`ProgressRecorder::record`] calls are ignored, while
    /// [`ProgressRecorder::flush`] can still persist the latest value recorded
    /// before the close (for example when the close path flushes a pending
    /// scroll event).
    pub const fn close(&mut self) {
        self.buffer.close();
    }

    /// Persist the newest recorded fraction, if it has not been persisted yet.
    ///
    /// Calling this without a new record is a no-op, so an old debounce that
    /// fires after a newer flush cannot write an older value back.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::save_progress`].
    pub fn flush(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        self.buffer.flush(self.service, self.id, now)
    }
}
