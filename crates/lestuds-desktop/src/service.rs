use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lestuds_core::{
    canonicalize, compose, Bench, ExtractionStatus, Item, ItemError, ItemId, ItemState, Medium,
    Moment, NewItem, Place, PlacePolicy, Section, SectionId, UrlError, UuidGen,
};
use lestuds_store::{
    config::{Config, ConfigError},
    paths, ArchivedSection, ExtractionWrite, FiledItem, InsertOutcome, MetadataPatch,
    MoveDirection, MoveOutcome, NewCapture, Run, RunId, Store, StoreError, SuggestionId, VerdictId,
};
use thiserror::Error;
use time::OffsetDateTime;

use crate::reader_document::ReaderDocument;
use crate::review::{ReviewDecision, ReviewService, ReviewSnapshot};

/// A failure while opening the desktop store or applying an action.
#[derive(Debug, Error)]
pub enum DesktopError {
    /// The capture URL is invalid or unsupported.
    #[error(transparent)]
    Url(#[from] UrlError),
    /// The typed capture text is not a web address.
    #[error("That doesn't look like a web address. Paste a full link, like https://example.com/article.")]
    NotAWebAddress,
    /// The background extraction worker failed.
    #[error(transparent)]
    Worker(#[from] lestuds_extract::WorkerError),
    /// The shared extraction worker reported a failed pass.
    #[error(transparent)]
    Extraction(#[from] lestuds_api::ExtractionRunError),
    /// The action needs a selected item, but none is selected.
    #[error("no item is selected")]
    NoSelection,
    /// The capture could not be constructed.
    #[error(transparent)]
    Item(#[from] ItemError),
    /// The action could not be completed in the shared database.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The shared configuration could not be read.
    #[error(transparent)]
    Config(#[from] ConfigError),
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
    /// A non-article detail screen may not write in this lifecycle state.
    #[error("cannot change a detail item in the {0:?} state")]
    DetailWriteNotAllowed(ItemState),
    /// This detail action does not apply to the item's medium.
    #[error("this action does not apply to a {0:?} item")]
    DetailActionNotAllowed(Medium),
    /// No section is available as a refresh/audit target.
    #[error("no section is available")]
    NoSection,
    /// The hosted API is not running, so commands have nowhere to report.
    #[error("section commands are unavailable because the API is not running")]
    RunTriggerUnavailable,
    /// A configured section command could not be started.
    #[error(transparent)]
    RunTrigger(#[from] lestuds_api::RunTriggerError),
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

/// Everything a non-article detail screen displays at open.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailSnapshot {
    /// The current item row.
    pub item: Item,
    /// The section display name, when the item is filed and the lane exists.
    pub section_name: Option<String>,
}

/// Per-item extraction state for row badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractionView {
    /// Persisted extraction status.
    pub status: ExtractionStatus,
    /// Whether a delayed retry is pending after an attempt.
    pub retrying: bool,
}

/// The display fields for one item on the bench.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchRow {
    /// Display title.
    pub title: String,
    /// The medium.
    pub medium: Medium,
    /// The section id, when the item is filed.
    pub section_id: Option<SectionId>,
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
    /// Extraction status and retry state for the row badge.
    pub extraction: ExtractionView,
    /// Whether the item has a link; without one there is nothing to extract.
    pub has_link: bool,
    /// The link, when there is one.
    pub url: Option<String>,
}

/// The ranked bench plus display rows for its entries.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchSnapshot {
    /// The core ranking result; `bench.entries` then `bench.later` is the board order.
    pub bench: Bench,
    /// Display rows keyed by item id.
    pub rows: HashMap<ItemId, BenchRow>,
    /// The other place that would hide the fewest items, when it beats the current
    /// place; the bench footer offers to switch there to reveal the excluded items.
    pub better_place: Option<Place>,
    /// The place this snapshot was composed for; the counts above describe it.
    pub place: Place,
}

impl BenchSnapshot {
    /// Return the display row for an item on the bench.
    #[must_use]
    pub fn row(&self, id: ItemId) -> Option<&BenchRow> {
        self.rows.get(&id)
    }
}

/// The most results a search palette query may show.
pub const SEARCH_LIMIT: u32 = 20;

/// Extra rows fetched so filtering Done/Archived cannot shrink a full page.
const SEARCH_FETCH_EXTRA: u32 = 20;

/// Upper bound on one enriched search fetch.
const SEARCH_FETCH_MAX: u32 = 100;

/// One enriched full-text search result for the command palette.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchRow {
    /// The matching item.
    pub item_id: ItemId,
    /// The item's current title.
    pub title: String,
    /// The section display name, when the item is filed.
    pub section: Option<String>,
    /// The section's id, when the item is filed; the lane colour follows it.
    pub section_id: Option<SectionId>,
    /// The medium, used to route activation.
    pub medium: Medium,
    /// Estimated minutes, if known.
    pub est_minutes: Option<u32>,
    /// The stored body fragment surrounding the match.
    pub snippet: String,
    /// Relevance score; higher is a better match.
    pub score: f64,
    /// The item's state; done and archived rows follow the live ones.
    pub state: ItemState,
}

/// The desktop interface to the shared SQLite store.
///
/// These methods are synchronous and should be called off the UI thread.
#[derive(Clone)]
pub struct DesktopService {
    home: std::path::PathBuf,
    store: Arc<Store>,
    reviews: ReviewService,
}

/// Queued, reading and done items plus the sections, loaded once per refresh.
#[derive(Debug, Clone)]
pub struct LiveItems {
    queued: Vec<Item>,
    reading: Vec<Item>,
    done: Vec<Item>,
    sections: Vec<Section>,
}

/// What the Add sheet saves.
#[derive(Debug, Clone)]
pub struct NewEntry {
    /// The id the item gets, chosen by the caller so it can find the row afterwards.
    pub id: ItemId,
    /// A web address (already normalised), absent for books, projects, courses and podcasts.
    pub link: Option<String>,
    /// The title; blank falls back to the link.
    pub title: String,
    /// Saved as the item's notes.
    pub notes: Option<String>,
    /// The kind.
    pub medium: Medium,
    /// A length the user typed; later extractions keep it.
    pub est_minutes: Option<u32>,
    /// A lane the user chose; `None` follows the capture destination (auto-file).
    pub section: Option<SectionId>,
    /// A previewed page stored with an article or paper so it is not fetched twice.
    pub content: Option<ExtractionWrite>,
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
        let store = Arc::new(store);
        Ok(Self {
            home: home.to_path_buf(),
            reviews: ReviewService::new(Arc::clone(&store)),
            store,
        })
    }

    /// Save an article, honouring the shared auto-file settings, and enqueue
    /// extraction without running it.
    ///
    /// The destination is resolved by [`Config::capture_destination`], the same
    /// helper the HTTP API uses, so an enabled auto-file default lands the capture
    /// at that lane's tail and everything else lands in the inbox.
    ///
    /// # Errors
    ///
    /// Returns an error if the URL is unsupported, the configuration cannot be
    /// read, or the capture cannot be saved.
    pub fn capture(&self, url: &str, now: OffsetDateTime) -> Result<InsertOutcome, DesktopError> {
        self.capture_as(url, Medium::Article, now)
    }

    /// Capture `url` as `medium`, landing where [`Self::capture`] would.
    ///
    /// Articles and papers are fetched by the extraction pass; videos, books,
    /// projects, courses and podcasts are kept as manual items with no fetched text or estimate.
    ///
    /// # Errors
    ///
    /// Returns an error if the URL is unsupported, the configuration cannot be
    /// read, or the capture cannot be saved.
    pub fn capture_as(
        &self,
        url: &str,
        medium: Medium,
        now: OffsetDateTime,
    ) -> Result<InsertOutcome, DesktopError> {
        let canonical = canonicalize(url)?;
        let config = Config::load(&self.home)?;
        let destination = config.capture_destination(&self.store)?;
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some(url.to_owned()),
                title: canonical.url,
                medium,
                section_id: destination.section_id,
                est_minutes: None,
            },
            now,
        )?;
        let outcome = self.store.insert_capture(&item, true)?;
        if let InsertOutcome::Duplicate(existing) = outcome {
            // Re-adding a finished item's URL means "I want this again".
            self.bring_back_to_inbox(existing, now)?;
        }
        Ok(outcome)
    }

    /// Create an item from the Add sheet in one store transaction.
    ///
    /// A duplicate link returns the existing item's id, brought back to the inbox when
    /// it was finished, and re-arms its extraction like any re-capture.
    ///
    /// # Errors
    ///
    /// Returns an error if the link is unsupported, the title is blank without a link,
    /// the medium needs a link that is missing, or the item cannot be saved.
    pub fn create_entry(
        &self,
        entry: NewEntry,
        now: OffsetDateTime,
    ) -> Result<InsertOutcome, DesktopError> {
        let canonical = entry.link.as_deref().map(canonicalize).transpose()?;
        let config = Config::load(&self.home)?;
        let destination = config.capture_destination(&self.store)?;
        let title = match (entry.title.trim(), &canonical) {
            ("", Some(canonical)) => canonical.url.clone(),
            (title, _) => title.to_owned(),
        };
        let mut item = Item::new(
            entry.id,
            NewItem {
                url: entry.link.clone(),
                title,
                medium: entry.medium,
                section_id: entry.section.or(destination.section_id),
                est_minutes: entry.est_minutes,
            },
            now,
        )?;
        item.notes = entry.notes.filter(|notes| !notes.trim().is_empty());
        let receipt = self.store.create_item(&NewCapture {
            item,
            content: entry.content,
            recover_duplicate: true,
        })?;
        if let InsertOutcome::Duplicate(existing) = receipt.outcome {
            self.bring_back_to_inbox(existing, now)?;
        }
        Ok(receipt.outcome)
    }

    /// The saved item with this link, if any: its id and title.
    ///
    /// # Errors
    ///
    /// Returns an error if the link is not a web address or the store cannot be read.
    pub fn saved_item_for(&self, link: &str) -> Result<Option<(ItemId, String)>, DesktopError> {
        let canonical = canonicalize(link)?;
        Ok(self
            .store
            .find_by_url_key(&canonical.key)?
            .map(|item| (item.id, item.title)))
    }

    /// List inbox items, newest update first.
    ///
    /// # Errors
    ///
    /// Returns an error if the inbox cannot be read.
    pub fn inbox(&self) -> Result<Vec<Item>, DesktopError> {
        self.items_in_state(ItemState::Inbox)
    }

    /// List every queued, reading or done item, for the Library.
    ///
    /// # Errors
    ///
    /// Returns an error if the items cannot be read.
    pub fn library(&self) -> Result<Vec<Item>, DesktopError> {
        let mut items = self.items_in_state(ItemState::Queued)?;
        items.extend(self.items_in_state(ItemState::Reading)?);
        items.extend(self.items_in_state(ItemState::Done)?);
        Ok(items)
    }

    /// Read the queued, reading and done items and the sections once, for
    /// [`Self::bench_from`] and [`Self::library_from`] to share.
    ///
    /// # Errors
    ///
    /// Returns an error if the items or sections cannot be read.
    pub fn load_live(&self) -> Result<LiveItems, DesktopError> {
        Ok(LiveItems {
            queued: self.items_in_state(ItemState::Queued)?,
            reading: self.items_in_state(ItemState::Reading)?,
            done: self.items_in_state(ItemState::Done)?,
            sections: self.store.list_sections()?,
        })
    }

    /// The Library list from an already loaded [`LiveItems`]; same rows and order as
    /// [`Self::library`].
    #[must_use]
    pub fn library_from(live: &LiveItems) -> Vec<Item> {
        live.queued
            .iter()
            .chain(&live.reading)
            .chain(&live.done)
            .cloned()
            .collect()
    }

    /// Extraction views for `items`, read with one bulk query. An item the store no
    /// longer knows falls back to its own status.
    ///
    /// # Errors
    ///
    /// Returns an error if the states cannot be read.
    pub fn extraction_views(
        &self,
        items: &[Item],
    ) -> Result<HashMap<ItemId, ExtractionView>, DesktopError> {
        let ids: Vec<ItemId> = items.iter().map(|item| item.id).collect();
        let states = self.store.extraction_states(&ids)?;
        Ok(items
            .iter()
            .map(|item| {
                let view = states.get(&item.id).map_or(
                    ExtractionView {
                        status: item.extraction_status,
                        retrying: false,
                    },
                    |&(status, retrying)| ExtractionView { status, retrying },
                );
                (item.id, view)
            })
            .collect())
    }

    /// List every section in display order.
    ///
    /// # Errors
    ///
    /// Returns an error if the sections cannot be read.
    pub fn sections(&self) -> Result<Vec<Section>, DesktopError> {
        Ok(self.store.list_sections()?)
    }

    /// Live (queued or reading) item counts per lane; a lane with none is absent.
    ///
    /// # Errors
    ///
    /// Returns an error if the counts cannot be read.
    pub fn lane_counts(&self) -> Result<HashMap<SectionId, usize>, DesktopError> {
        Ok(self.store.live_item_counts()?.into_iter().collect())
    }

    /// Read one item's extraction status and retry state.
    ///
    /// # Errors
    ///
    /// Returns an error if the item does not exist or cannot be read.
    pub fn extraction_view(&self, id: ItemId) -> Result<ExtractionView, DesktopError> {
        let (status, retrying) = self.store.extraction_state(id)?;
        Ok(ExtractionView { status, retrying })
    }

    /// Re-arm failed or dead inbox extractions so Extract can run them again.
    ///
    /// # Errors
    ///
    /// Returns an error if the inbox or a write cannot be read or updated.
    pub fn rearm_failed_extractions(&self, now: OffsetDateTime) -> Result<usize, DesktopError> {
        Ok(self.store.rearm_failed_extractions(now)?)
    }

    /// The shared store handle, for the API host and callers that run the worker.
    #[must_use]
    pub const fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// The review queue with section and item display names.
    ///
    /// # Errors
    ///
    /// Returns an error if the queue cannot be read.
    pub fn reviews(&self) -> Result<ReviewSnapshot, DesktopError> {
        Ok(self.reviews.reviews()?)
    }

    /// Accept a pending freshness suggestion.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store's accept rule.
    pub fn accept_suggestion(
        &self,
        id: SuggestionId,
        now: OffsetDateTime,
    ) -> Result<ItemId, DesktopError> {
        Ok(self.reviews.accept_suggestion(id, now)?)
    }

    /// Reject a pending freshness suggestion.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store's reject rule.
    pub fn reject_suggestion(&self, id: SuggestionId) -> Result<(), DesktopError> {
        Ok(self.reviews.reject_suggestion(id)?)
    }

    /// Accept a pending audit verdict.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store's verdict rule, including the
    /// required delete confirmation.
    pub fn accept_verdict(
        &self,
        id: VerdictId,
        confirm_delete: bool,
        now: OffsetDateTime,
    ) -> Result<Option<ItemId>, DesktopError> {
        Ok(self.reviews.accept_verdict(id, confirm_delete, now)?)
    }

    /// Dismiss a pending audit verdict.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store's dismiss rule.
    pub fn dismiss_verdict(&self, id: VerdictId) -> Result<(), DesktopError> {
        Ok(self.reviews.dismiss_verdict(id)?)
    }

    /// Apply a prepared review decision.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn review_decision(
        &self,
        decision: ReviewDecision,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        Ok(self.reviews.decide(decision, now)?)
    }

    /// Read the current state of one freshness run.
    ///
    /// # Errors
    ///
    /// Returns an error if the run cannot be read.
    pub fn run(&self, id: RunId) -> Result<Option<Run>, DesktopError> {
        Ok(self.reviews.run(id)?)
    }

    /// Search titles and extracted bodies, enriching each hit for the palette.
    ///
    /// The FTS query itself fixes relevance order and the snippet; item rows and
    /// section names only supply display fields. Callers run this off the render
    /// thread. A blank query returns no rows without touching the database.
    ///
    /// # Errors
    ///
    /// Returns an error if the search, an item read or the section list fails.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchRow>, DesktopError> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        if limit == 0 {
            return Ok(Vec::new());
        }
        let fetch_limit = limit
            .saturating_add(SEARCH_FETCH_EXTRA)
            .min(SEARCH_FETCH_MAX.max(limit));
        let hits = self.store.search(query, fetch_limit)?;
        if hits.is_empty() {
            return Ok(Vec::new());
        }
        let wanted = usize::try_from(limit).unwrap_or(0);
        let sections: HashMap<SectionId, String> = self
            .store
            .list_sections()?
            .into_iter()
            .map(|section| (section.id, section.name))
            .collect();
        // Live rows first, then finished ones, each in relevance order.
        let mut rows = Vec::with_capacity(wanted.min(hits.len()));
        let mut finished = Vec::new();
        for hit in hits {
            if rows.len() >= wanted {
                break;
            }
            let Some(item) = self.store.get_item(hit.item_id)? else {
                continue;
            };
            let target = if matches!(item.state, ItemState::Done | ItemState::Archived) {
                &mut finished
            } else {
                &mut rows
            };
            target.push(SearchRow {
                item_id: hit.item_id,
                title: hit.title,
                section: item.section_id.and_then(|id| sections.get(&id).cloned()),
                section_id: item.section_id,
                medium: item.medium,
                est_minutes: item.est_minutes,
                snippet: hit.snippet,
                score: hit.score,
                state: item.state,
            });
        }
        let room = wanted.saturating_sub(rows.len());
        rows.extend(finished.into_iter().take(room));
        Ok(rows)
    }

    /// Bring a done or archived item back to the inbox; see
    /// [`Store::bring_back_to_inbox`]. Returns whether it moved.
    ///
    /// # Errors
    ///
    /// Returns an error if the item is missing or the write fails.
    pub fn bring_back_to_inbox(
        &self,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<bool, DesktopError> {
        self.store
            .bring_back_to_inbox(id, now)
            .map_err(|error| match error {
                StoreError::NotFound => DesktopError::ItemNotFound,
                other => DesktopError::Store(other),
            })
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
        let live = self.load_live()?;
        self.bench_from(&live, moment, now)
    }

    /// [`Self::bench`] over items already loaded by [`Self::load_live`].
    ///
    /// # Errors
    ///
    /// Returns an error if the extraction states cannot be read.
    pub fn bench_from(
        &self,
        live: &LiveItems,
        moment: &Moment,
        now: OffsetDateTime,
    ) -> Result<BenchSnapshot, DesktopError> {
        let items: Vec<Item> = live.queued.iter().chain(&live.reading).cloned().collect();
        let sections = &live.sections;

        let by_id: HashMap<ItemId, &Item> = items.iter().map(|item| (item.id, item)).collect();
        let section_names: HashMap<SectionId, &str> = sections
            .iter()
            .map(|section| (section.id, section.name.as_str()))
            .collect();
        let bench = compose(&items, sections, moment, now, &PlacePolicy::default());
        let board_items: Vec<Item> = bench
            .board()
            .filter_map(|entry| by_id.get(&entry.item_id).map(|item| (*item).clone()))
            .collect();
        let extractions = self.extraction_views(&board_items)?;

        let rows: HashMap<ItemId, BenchRow> = bench
            .board()
            .filter_map(|entry| {
                let item = by_id.get(&entry.item_id)?;
                let section_name = item
                    .section_id
                    .and_then(|id| section_names.get(&id))
                    .map(|name| (*name).to_owned());
                let extraction = extractions
                    .get(&item.id)
                    .copied()
                    .unwrap_or(ExtractionView {
                        status: item.extraction_status,
                        retrying: false,
                    });
                Some((
                    entry.item_id,
                    BenchRow {
                        title: item.title.clone(),
                        medium: item.medium,
                        section_id: item.section_id,
                        section_name,
                        est_minutes: item.est_minutes,
                        progress: item.progress,
                        position_hint: item.position_hint.clone(),
                        state: item.state,
                        extraction,
                        has_link: item.url.is_some(),
                        url: item.url.clone(),
                    },
                ))
            })
            .collect();

        let better_place = [Place::Desk, Place::Phone, Place::Bed]
            .into_iter()
            .filter(|place| *place != moment.place)
            .map(|place| {
                let other = Moment { place, ..*moment };
                let excluded = compose(&items, sections, &other, now, &PlacePolicy::default())
                    .excluded_by_place;
                (place, excluded)
            })
            .filter(|(_, excluded)| *excluded < bench.excluded_by_place)
            .min_by_key(|(_, excluded)| *excluded)
            .map(|(place, _)| place);

        Ok(BenchSnapshot {
            bench,
            rows,
            better_place,
            place: moment.place,
        })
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

    /// Read one item as stored, for an undo snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error if the item cannot be read.
    pub fn item(&self, id: ItemId) -> Result<Option<Item>, DesktopError> {
        Ok(self.store.get_item(id)?)
    }

    /// Complete an item, returning the state it had inside the write.
    ///
    /// # Errors
    ///
    /// Same as [`DesktopService::complete`].
    pub fn complete_returning_state(
        &self,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<ItemState, DesktopError> {
        Ok(self.store.complete_item_prior(id, now)?)
    }

    /// Delete an item for good, returning the snapshot [`DesktopService::restore_item`]
    /// needs to bring it back.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::ItemNotFound`] if the item is already gone, or a
    /// store error if the transaction fails.
    pub fn delete_item_snapshot(
        &self,
        id: ItemId,
    ) -> Result<lestuds_store::DeletedItem, DesktopError> {
        self.store
            .delete_item_snapshot(id)
            .map_err(|error| match error {
                StoreError::NotFound => DesktopError::ItemNotFound,
                other => DesktopError::Store(other),
            })
    }

    /// Put a deleted item back from its snapshot.
    ///
    /// # Errors
    ///
    /// Returns the store's `UndoUnavailable` when the item's URL was captured again
    /// or its lane is gone.
    pub fn restore_item(&self, snapshot: &lestuds_store::DeletedItem) -> Result<(), DesktopError> {
        Ok(self.store.restore_item(snapshot)?)
    }

    /// Snooze an item, returning the `snoozed_until` it had inside the write.
    ///
    /// # Errors
    ///
    /// Same as [`DesktopService::snooze`].
    pub fn snooze_returning_previous(
        &self,
        id: ItemId,
        until: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<Option<OffsetDateTime>, DesktopError> {
        Ok(self.store.snooze_item_prior(id, until, now)?)
    }

    /// Undo a completion that wrote `finished_at`.
    ///
    /// # Errors
    ///
    /// Returns an error if the item changed since or cannot be written.
    pub fn undo_complete(
        &self,
        id: ItemId,
        was_reading: bool,
        finished_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.store
            .undo_complete(id, was_reading, finished_at, now)?;
        Ok(())
    }

    /// Undo a snooze, restoring `previous`.
    ///
    /// # Errors
    ///
    /// Returns an error if the snooze changed since or cannot be written.
    pub fn undo_snooze(
        &self,
        id: ItemId,
        previous: Option<OffsetDateTime>,
        expected: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.store.undo_snooze(id, previous, expected, now)?;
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

    /// Load one item for a non-article detail screen.
    ///
    /// Archived items are still readable here: they never appear on the bench or
    /// in search, but the controller refuses every write on them, so an explicit
    /// route cannot bypass the state rules. Every state is otherwise
    /// inspectable.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::ItemNotFound`] when the item is missing, or a
    /// store error if the row or its section cannot be read.
    pub fn detail(&self, id: ItemId) -> Result<DetailSnapshot, DesktopError> {
        let item = self.store.get_item(id)?.ok_or(DesktopError::ItemNotFound)?;
        let section_name = match item.section_id {
            Some(section) => self.store.get_section(section)?.map(|section| section.name),
            None => None,
        };
        Ok(DetailSnapshot { item, section_name })
    }

    /// Persist a video's or paper's manual position hint.
    ///
    /// # Errors
    ///
    /// Returns the store's validation, state or missing-row error.
    pub fn set_position_hint(
        &self,
        id: ItemId,
        hint: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Item, DesktopError> {
        Ok(self.store.set_position_hint(id, hint, now)?)
    }

    /// Persist a book's current page and total.
    ///
    /// # Errors
    ///
    /// Returns the store's bounds, state or missing-row error.
    pub fn set_pages(
        &self,
        id: ItemId,
        page: u32,
        total_pages: u32,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.store.set_pages(id, page, total_pages, now)?;
        Ok(())
    }

    /// Persist a course's progress, as a whole percent.
    ///
    /// # Errors
    ///
    /// Returns the store's state or missing-row error.
    pub fn set_course_progress(
        &self,
        id: ItemId,
        percent: u8,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.store
            .set_manual_progress(id, f64::from(percent.min(100)) / 100.0, now)?;
        Ok(())
    }

    /// Persist a project's plain-text notes.
    ///
    /// Done and archived items are refused inside the store write's own
    /// transaction, matching the position-hint rule, and blank text clears the
    /// column. Only `notes` and the update timestamp are written.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::DetailWriteNotAllowed`] for done or archived
    /// items, [`DesktopError::ItemNotFound`] when missing, or a store error.
    pub fn set_detail_notes(
        &self,
        id: ItemId,
        notes: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Item, DesktopError> {
        self.store
            .set_notes(id, notes, now)
            .map_err(|error| match error {
                StoreError::NotFound => DesktopError::ItemNotFound,
                StoreError::NotesNotAllowed(state) => DesktopError::DetailWriteNotAllowed(state),
                other => DesktopError::Store(other),
            })
    }

    /// Set or clear an item's estimate; `false` when it already had that value.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::ItemNotFound`] when the item is gone, or a store error.
    pub fn set_estimate(
        &self,
        id: ItemId,
        minutes: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<bool, DesktopError> {
        let current = self.store.get_item(id)?.ok_or(DesktopError::ItemNotFound)?;
        if current.est_minutes == minutes {
            return Ok(false);
        }
        self.store
            .update_metadata(
                id,
                &MetadataPatch {
                    est_minutes: Some(minutes),
                    ..MetadataPatch::default()
                },
                now,
            )
            .map_err(|error| match error {
                StoreError::NotFound => DesktopError::ItemNotFound,
                other => DesktopError::Store(other),
            })?;
        Ok(true)
    }

    /// Mark a video or paper watched/read by recording full progress.
    ///
    /// Only videos and papers accept this; any other medium is refused before
    /// the store is touched. A queued item moves to reading and gains progress
    /// in one store transaction, so a failure cannot leave a reading item
    /// without progress. Done, archived and inbox items are refused.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::DetailActionNotAllowed`] for other media,
    /// [`DesktopError::DetailWriteNotAllowed`] for done, archived and inbox
    /// items, [`DesktopError::ItemNotFound`] when missing, or a store error.
    pub fn mark_consumed(&self, id: ItemId, now: OffsetDateTime) -> Result<(), DesktopError> {
        let item = self.store.get_item(id)?.ok_or(DesktopError::ItemNotFound)?;
        if !matches!(item.medium, Medium::Video | Medium::Paper | Medium::Podcast) {
            return Err(DesktopError::DetailActionNotAllowed(item.medium));
        }
        self.store
            .mark_consumed(id, now)
            .map(|_| ())
            .map_err(|error| match error {
                StoreError::NotFound => DesktopError::ItemNotFound,
                StoreError::ProgressNotAllowed(state) => DesktopError::DetailWriteNotAllowed(state),
                other => DesktopError::Store(other),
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
    pub fn progress_recorder(&self, id: ItemId) -> ProgressRecorder<'_> {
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
    ) -> Result<Section, DesktopError> {
        let (_, section) =
            self.store
                .triage_item(&id.to_string(), section, estimate, &UuidGen, now)?;
        Ok(section)
    }

    /// Like [`DesktopService::triage`], also returning what filing changed so
    /// [`DesktopService::undo_triage`] can revert it.
    ///
    /// # Errors
    ///
    /// Same as [`DesktopService::triage`].
    pub fn triage_filed(
        &self,
        id: ItemId,
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(FiledItem, Section), DesktopError> {
        Ok(self
            .store
            .triage_item_filed(&id.to_string(), section, estimate, &UuidGen, now)?)
    }

    /// Like [`DesktopService::triage_many`], also returning what filing changed.
    ///
    /// # Errors
    ///
    /// Same as [`DesktopService::triage_many`].
    pub fn triage_many_filed(
        &self,
        ids: &[ItemId],
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(Vec<FiledItem>, Section), DesktopError> {
        Ok(self
            .store
            .triage_many_filed(ids, section, estimate, &UuidGen, now)?)
    }

    /// Return filed items to the inbox while they are still where filing left them.
    ///
    /// # Errors
    ///
    /// Returns the store's `UndoUnavailable` when no item still matches.
    pub fn undo_triage(
        &self,
        filed: &[FiledItem],
        now: OffsetDateTime,
    ) -> Result<usize, DesktopError> {
        Ok(self.store.undo_triage(filed, now)?)
    }

    /// Set the single focus section, or clear it with `None`.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] if the section is unknown or archived, or
    /// if the transactional write fails.
    pub fn set_focus(&self, section: Option<SectionId>) -> Result<(), DesktopError> {
        self.store.set_focus(section)?;
        Ok(())
    }

    /// Create an empty lane at the end of the lane order.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] for a blank or duplicate name, or if the
    /// write fails.
    pub fn create_lane(&self, name: &str) -> Result<Section, DesktopError> {
        Ok(self.store.create_section(name, &UuidGen)?)
    }

    /// Rename a lane.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] for a blank or duplicate name, an unknown
    /// lane, or a failed write.
    pub fn rename_lane(&self, id: SectionId, name: &str) -> Result<Section, DesktopError> {
        Ok(self.store.rename_section(id, name)?)
    }

    /// Choose a lane's colour (`0..=7`), or `None` for the automatic one.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] for an out-of-range colour, an unknown
    /// lane, or a failed write.
    pub fn set_lane_colour(&self, id: SectionId, colour: Option<u8>) -> Result<(), DesktopError> {
        self.store.set_section_colour(id, colour)?;
        Ok(())
    }

    /// Move a lane one place; `false` when it is already at that end.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] for an unknown lane or a failed write.
    pub fn move_lane(&self, id: SectionId, direction: MoveDirection) -> Result<bool, DesktopError> {
        Ok(self.store.move_section(id, direction)?)
    }

    /// Remove a lane: its live items return to the Inbox and its history stays.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] for an unknown lane or a failed write.
    pub fn remove_lane(
        &self,
        id: SectionId,
        now: OffsetDateTime,
    ) -> Result<ArchivedSection, DesktopError> {
        Ok(self.store.archive_section(id, now)?)
    }

    /// Move a queued item one row within its estimate group.
    ///
    /// The store owns the ordering rules; this passes [`MoveOutcome`] through so
    /// the controller can show a notice for a lane edge or an estimate-group
    /// boundary instead of treating either as an error.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] if the item is missing, not queued, or the
    /// priority write fails.
    pub fn move_item(
        &self,
        id: ItemId,
        direction: MoveDirection,
    ) -> Result<MoveOutcome, DesktopError> {
        Ok(self.store.move_item(id, direction)?)
    }

    /// Move a queued or reading item to another lane; `false` when it is already there.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] when the item or lane is gone or the item
    /// is not queued or reading.
    pub fn refile_item(
        &self,
        id: ItemId,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<bool, DesktopError> {
        Ok(self.store.refile_item(id, section, now)?)
    }

    /// Change an item's kind; `false` when it already has that kind.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] when the item is gone or the kind needs a
    /// URL the item lacks.
    pub fn set_medium(
        &self,
        id: ItemId,
        medium: Medium,
        now: OffsetDateTime,
    ) -> Result<bool, DesktopError> {
        Ok(self.store.set_medium(id, medium, now)?)
    }

    /// File a batch of inbox items into one section in a single transaction.
    ///
    /// Every item must still be in the inbox; one invalid id rolls the whole
    /// batch back, including a newly created lane. This method only writes the
    /// store: the caller records the returned lane as the last-used default
    /// under the shared config lock (R6), using [`crate::background::triage_many`]
    /// asynchronously or [`crate::background::triage_many_blocking`] from a
    /// synchronous test path.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::Store`] for an empty batch, a missing or non-inbox
    /// item, an invalid lane name, or a write failure.
    pub fn triage_many(
        &self,
        ids: &[ItemId],
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(usize, Section), DesktopError> {
        Ok(self
            .store
            .triage_many(ids, section, estimate, &UuidGen, now)?)
    }

    /// Read every item in `state`, walking the store's keyset pages.
    fn items_in_state(&self, state: ItemState) -> Result<Vec<Item>, DesktopError> {
        Ok(self.store.list_all_in_state(state)?)
    }
}

/// Shared state for debounced reading-progress writes.
///
/// The buffer distinguishes the newest emitted fraction from the fraction last
/// persisted and the fraction currently being written by a background task. A
/// debounce timer can therefore fire late without writing an older value over a
/// newer flush, and the reader can flush once when it closes to persist a final
/// scroll event whose debounce never ran.
#[derive(Debug)]
pub struct ProgressBuffer {
    latest: Option<f64>,
    latest_sequence: u64,
    flushed: Option<f64>,
    flushed_sequence: u64,
    inflight: Option<(u64, f64)>,
    sequence: u64,
    closed: bool,
    write_lock: Arc<Mutex<()>>,
    committed_sequence: Arc<AtomicU64>,
}

impl Default for ProgressBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl ProgressBuffer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            latest: None,
            latest_sequence: 0,
            flushed: None,
            flushed_sequence: 0,
            inflight: None,
            sequence: 0,
            closed: false,
            write_lock: Arc::new(Mutex::new(())),
            committed_sequence: Arc::new(AtomicU64::new(0)),
        }
    }

    pub const fn record(&mut self, fraction: f64) -> Result<(), DesktopError> {
        if self.closed {
            return Ok(());
        }
        if !fraction.is_finite() {
            return Err(DesktopError::InvalidProgress);
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.latest = Some(fraction.clamp(0.0, 1.0));
        self.latest_sequence = self.sequence;
        Ok(())
    }

    pub const fn close(&mut self) {
        self.closed = true;
    }

    pub const fn latest(&self) -> Option<f64> {
        self.latest
    }

    /// Clone the write lock shared by this reader's background writes.
    #[must_use]
    pub fn write_lock(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.write_lock)
    }

    /// Whether a write is currently in flight.
    #[must_use]
    pub const fn has_inflight(&self) -> bool {
        self.inflight.is_some()
    }

    /// Shared marker of the newest sequence that reached the database.
    #[must_use]
    pub fn committed_sequence(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.committed_sequence)
    }

    /// Take the newest unpersisted fraction for a background write.
    ///
    /// Writes are single-flight: while one is in flight no second write is
    /// emitted, even when a newer fraction has been recorded. The sequence number
    /// identifies the exact value being written.
    pub fn take_due(&mut self) -> Option<(u64, f64)> {
        if self.inflight.is_some() {
            return None;
        }
        let fraction = self.latest?;
        if self.latest_sequence <= self.flushed_sequence {
            return None;
        }
        self.inflight = Some((self.latest_sequence, fraction));
        Some((self.latest_sequence, fraction))
    }

    /// Confirm a completed write. Stale confirmations are ignored.
    pub fn confirm(&mut self, sequence: u64) -> bool {
        let Some((inflight_sequence, fraction)) = self.inflight else {
            return false;
        };
        if inflight_sequence != sequence {
            return false;
        }
        self.flushed = Some(fraction);
        self.flushed_sequence = inflight_sequence;
        self.committed_sequence
            .fetch_max(inflight_sequence, Ordering::AcqRel);
        self.inflight = None;
        true
    }

    /// Put a failed write back in the pending set.
    pub fn cancel(&mut self, sequence: u64) {
        if self
            .inflight
            .is_some_and(|(inflight, _)| inflight == sequence)
        {
            self.inflight = None;
        }
    }

    /// Synchronously flush the newest fraction, waiting for any in-flight writer.
    pub fn flush(
        &mut self,
        service: &DesktopService,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(fraction) = self.latest else {
            return Ok(());
        };
        if self.latest_sequence <= self.flushed_sequence {
            return Ok(());
        }
        let guard = self
            .write_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        service.save_progress(id, fraction, now)?;
        drop(guard);
        self.flushed = Some(fraction);
        self.flushed_sequence = self.latest_sequence;
        self.committed_sequence
            .fetch_max(self.latest_sequence, Ordering::AcqRel);
        self.inflight = None;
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
