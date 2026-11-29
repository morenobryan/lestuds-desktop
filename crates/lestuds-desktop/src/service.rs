use std::path::Path;

use lestuds_core::{
    canonicalize, Item, ItemError, ItemId, ItemState, Medium, NewItem, UrlError, UuidGen,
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
        let mut filter = ItemFilter {
            state: Some(ItemState::Inbox),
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
}
