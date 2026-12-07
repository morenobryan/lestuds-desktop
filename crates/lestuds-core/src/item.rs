//! Item entities and their lifecycle types.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::error::ItemError;
use crate::id::{ItemId, SectionId};

/// The medium of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Medium {
    /// A written article.
    Article,
    /// An academic paper.
    Paper,
    /// A video.
    Video,
    /// A book.
    Book,
    /// A project (multi-part work).
    Project,
    /// A course (a multi-part programme of study).
    Course,
    /// A podcast show or episode.
    Podcast,
}

impl Medium {
    /// Whether this medium requires a URL to be consumable.
    const fn requires_url(self) -> bool {
        matches!(self, Self::Article | Self::Paper | Self::Video)
    }
}

/// The lifecycle state of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// Newly captured, no section assigned.
    Inbox,
    /// Assigned to a section, waiting to be consumed.
    Queued,
    /// Currently being read/consumed.
    Reading,
    /// Fully consumed.
    Done,
    /// Moved out of active use.
    Archived,
}

/// The status of content extraction for an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractionStatus {
    /// Not yet attempted.
    Pending,
    /// Extraction succeeded.
    Ok,
    /// Extraction failed.
    Failed,
    /// Requires manual intervention.
    Manual,
}

/// The constructor input for a new [`Item`]. Not persisted on its own.
#[derive(Debug, Clone)]
pub struct NewItem {
    /// The source URL, if any.
    pub url: Option<String>,
    /// Display title.
    pub title: String,
    /// The medium type.
    pub medium: Medium,
    /// Optional section to queue into.
    pub section_id: Option<SectionId>,
    /// Estimated reading/consumption minutes.
    pub est_minutes: Option<u32>,
}

/// A captured item (article, video, paper, etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Unique identifier.
    pub id: ItemId,
    /// Source URL.
    pub url: Option<String>,
    /// Display title.
    pub title: String,
    /// Medium type.
    pub medium: Medium,
    /// Assigned section, if any.
    pub section_id: Option<SectionId>,
    /// Author or source attribution.
    pub byline: Option<String>,
    /// Site or publication name.
    pub site: Option<String>,
    /// Current lifecycle state.
    pub state: ItemState,
    /// Consumption progress in \[0.0, 1.0\].
    pub progress: f64,
    /// Extraction status.
    pub extraction_status: ExtractionStatus,
    /// When the item was added.
    #[serde(with = "time::serde::rfc3339")]
    pub added_at: OffsetDateTime,
    /// When the item was last updated.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Priority multiplier (default 1.0).
    pub priority: f64,
    /// Snoozed until this time, if applicable.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub snoozed_until: Option<OffsetDateTime>,
    /// Word count, if known.
    pub word_count: Option<u32>,
    /// Estimated minutes.
    pub est_minutes: Option<u32>,
    /// Free-form notes.
    pub notes: Option<String>,
    /// When the item was last opened.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub last_opened_at: Option<OffsetDateTime>,
    /// When consumption started.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub started_at: Option<OffsetDateTime>,
    /// When consumption finished.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub finished_at: Option<OffsetDateTime>,
    /// Total pages, if known.
    pub total_pages: Option<u32>,
    /// A hint for position within the item.
    pub position_hint: Option<String>,
    /// Total minutes consumed.
    pub total_minutes: Option<u32>,
}

impl Item {
    /// Create a new item from constructor input.
    ///
    /// Validates title (non-blank) and URL requirements, then sets the initial
    /// state based on whether a section is assigned.
    ///
    /// # Errors
    ///
    /// Returns [`ItemError::EmptyTitle`] if the title is blank after trimming.
    /// Returns [`ItemError::UrlRequired`] if the medium requires a URL but none was given.
    pub fn new(id: ItemId, input: NewItem, now: OffsetDateTime) -> Result<Self, ItemError> {
        let title = input.title.trim().to_string();
        if title.is_empty() {
            return Err(ItemError::EmptyTitle);
        }
        if input.medium.requires_url() && input.url.is_none() {
            return Err(ItemError::UrlRequired);
        }

        let state = if input.section_id.is_some() {
            ItemState::Queued
        } else {
            ItemState::Inbox
        };

        Ok(Self {
            id,
            url: input.url,
            title,
            medium: input.medium,
            section_id: input.section_id,
            byline: None,
            site: None,
            state,
            progress: 0.0,
            extraction_status: ExtractionStatus::Pending,
            added_at: now,
            updated_at: now,
            priority: 1.0,
            snoozed_until: None,
            word_count: None,
            est_minutes: input.est_minutes,
            notes: None,
            last_opened_at: None,
            started_at: None,
            finished_at: None,
            total_pages: None,
            position_hint: None,
            total_minutes: None,
        })
    }
}
