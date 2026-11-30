use std::collections::HashMap;
use std::path::Path;

use lestuds_core::{
    canonicalize, compose, Bench, Item, ItemError, ItemId, ItemState, Medium, Moment, NewItem,
    PlacePolicy, SectionId, UrlError, UuidGen,
};
use lestuds_store::{paths, InsertOutcome, ItemFilter, Store, StoreError};
use thiserror::Error;
use time::OffsetDateTime;

/// A failure while opening the desktop store or applying an action.
#[derive(Debug, Error)]
pub enum DesktopError {
    /// The capture URL is invalid or unsupported.
    #[error(transparent)]
    Url(#[from] UrlError),
    /// The capture could not be constructed.
    #[error(transparent)]
    Item(#[from] ItemError),
    /// The action could not be completed in the shared database.
    #[error(transparent)]
    Store(#[from] StoreError),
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
