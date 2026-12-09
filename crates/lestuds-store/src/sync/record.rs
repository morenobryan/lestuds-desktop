//! The wire types shared with the FFI crates: [`SyncRecord`] and its typed payloads.

use std::fmt;
use std::str::FromStr;

use lestuds_core::{ExtractionStatus, ItemState, Medium, SectionKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a synced record is. The record name in `CloudKit` is `<kind>.<id>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncKind {
    /// A lane (`sections` row).
    Section,
    /// An item without its reading progress.
    Item,
    /// An item's reading columns: progress, position hint, last opened.
    Progress,
    /// An item's stored text (`item_content` row).
    Content,
}

impl SyncKind {
    /// Every kind, in apply order.
    pub const ALL: [Self; 4] = [Self::Section, Self::Item, Self::Progress, Self::Content];

    /// The text stored in the `kind` columns and used in record names.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Section => "section",
            Self::Item => "item",
            Self::Progress => "progress",
            Self::Content => "content",
        }
    }
}

impl fmt::Display for SyncKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SyncKind {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        Self::ALL.into_iter().find(|k| k.as_str() == s).ok_or(())
    }
}

/// A record's identity: its kind and uuid text.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RecordRef {
    /// The record kind.
    pub kind: SyncKind,
    /// The section or item uuid.
    pub id: String,
}

impl RecordRef {
    /// Build a reference.
    #[must_use]
    pub fn new(kind: SyncKind, id: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
        }
    }
}

/// One record as the host (`CloudKit`) sees it. See the design spec, "The JSON contract".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncRecord {
    /// The record kind.
    pub kind: SyncKind,
    /// The section or item uuid. `progress` and `content` use their item's uuid.
    pub id: String,
    /// When the change was made, in unix milliseconds. A remote deletion whose time is
    /// unknown (`CloudKit` reports none) passes `0`; see [`crate::sync::merge::resolve`].
    pub modified_at: i64,
    /// A tombstone. `payload` is then absent.
    #[serde(default)]
    pub deleted: bool,
    /// The typed payload of the kind, as JSON. Unknown fields are ignored on read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// `CloudKit`'s encoded system fields, base64 text, or null.
    #[serde(default)]
    pub system_fields: Option<String>,
}

impl SyncRecord {
    /// This record's identity.
    #[must_use]
    pub fn key(&self) -> RecordRef {
        RecordRef::new(self.kind, self.id.clone())
    }
}

/// Payload of a `section` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionPayload {
    /// Display name.
    pub name: String,
    /// Lane kind.
    pub kind: SectionKind,
    /// Ordering position.
    pub position: i64,
    /// Whether this is the focus lane.
    #[serde(default)]
    pub is_focus: bool,
    /// When the lane was archived, if it was.
    #[serde(default)]
    pub archived_at: Option<String>,
    /// Chosen colour index, if any.
    #[serde(default)]
    pub colour: Option<u8>,
}

/// Payload of an `item` record: the row minus reading progress, `updated_at` and the
/// derived `url_key`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ItemPayload {
    /// Source URL.
    #[serde(default)]
    pub url: Option<String>,
    /// Display title.
    pub title: String,
    /// Author.
    #[serde(default)]
    pub byline: Option<String>,
    /// Site or publication.
    #[serde(default)]
    pub site: Option<String>,
    /// Kind of item.
    pub medium: Medium,
    /// The lane, if filed.
    #[serde(default)]
    pub section_id: Option<String>,
    /// Estimated minutes.
    #[serde(default)]
    pub est_minutes: Option<u32>,
    /// Total minutes of the whole item.
    #[serde(default)]
    pub total_minutes: Option<u32>,
    /// Lifecycle state.
    pub state: ItemState,
    /// Order within the lane.
    pub priority: f64,
    /// Total pages, for books.
    #[serde(default)]
    pub total_pages: Option<u32>,
    /// Snoozed until this instant (RFC 3339).
    #[serde(default)]
    pub snoozed_until: Option<String>,
    /// Extraction status.
    pub extraction_status: ExtractionStatus,
    /// Word count.
    #[serde(default)]
    pub word_count: Option<u32>,
    /// Notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// When it was captured (RFC 3339).
    pub added_at: String,
    /// When reading started (RFC 3339).
    #[serde(default)]
    pub started_at: Option<String>,
    /// When it was finished (RFC 3339).
    #[serde(default)]
    pub finished_at: Option<String>,
}

/// Payload of a `progress` record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgressPayload {
    /// Reading progress in `0.0..=1.0`.
    pub progress: f64,
    /// Manual position hint.
    #[serde(default)]
    pub position_hint: Option<String>,
    /// When the item was last opened (RFC 3339).
    #[serde(default)]
    pub last_opened_at: Option<String>,
}

/// Payload of a `content` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentPayload {
    /// The extracted HTML.
    pub html: String,
    /// The plain text, which is what the search index holds.
    pub text: String,
    /// Words in `text`.
    pub word_count: u32,
    /// The title extraction wrote, if it wrote one.
    #[serde(default)]
    pub extracted_title: Option<String>,
}
