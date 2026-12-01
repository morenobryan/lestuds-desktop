//! JSON request and response payloads for the capture contract.
//!
//! Response types are deliberately small wrappers around the store's domain types.
//! `items` pages carry an opaque `next` cursor; search pages use the same envelope
//! but their entries are [`SearchHitDto`] values with a snippet and bm25 score.

use lestuds_core::{Item, Medium, SectionKind};
use lestuds_store::Content;
use serde::{Deserialize, Serialize};

/// `POST /api/v1/sections` body. `kind` defaults to evergreen.
#[derive(Debug, Deserialize)]
pub struct CreateSectionRequest {
    /// Display name; uniqueness is case-insensitive after trimming.
    pub name: String,
    /// Optional section kind; omitted means [`SectionKind::Evergreen`].
    #[serde(default)]
    pub kind: Option<SectionKind>,
}

/// `POST /api/v1/items` body for both URL captures and manual items.
///
/// Missing metadata is the extractor's job. A capture with neither a URL nor a
/// section lands in the inbox; a section files it at that lane's tail.
#[derive(Debug, Deserialize)]
pub struct CaptureRequest {
    /// The source URL for an article, paper or video.
    pub url: Option<String>,
    /// Display title; URL captures fall back to the canonical URL until extraction.
    pub title: Option<String>,
    /// Author or source attribution.
    pub byline: Option<String>,
    /// Site or publication name.
    pub site: Option<String>,
    /// The medium; defaults to article.
    pub medium: Option<Medium>,
    /// Total consumption time already known by the client.
    pub total_minutes: Option<u32>,
    /// Estimated consumption minutes.
    pub est_minutes: Option<u32>,
    /// Section to file into, by id.
    pub section_id: Option<String>,
    /// Section to file into, creating it when needed, by name.
    pub section_name: Option<String>,
}

/// `?force=true` on a capture returns and re-arms the existing duplicate.
#[derive(Debug, Default, Deserialize)]
pub struct ForceQuery {
    /// Whether a duplicate should be returned instead of a `409`.
    #[serde(default)]
    pub force: bool,
}

/// `GET /api/v1/items` without `q`.
#[derive(Debug, Serialize)]
pub struct ItemPage {
    /// The items in `(updated_at, id)` descending order.
    pub items: Vec<Item>,
    /// The cursor for the following page, or `null`.
    pub next: Option<String>,
}

/// `GET /api/v1/items?q=…`.
#[derive(Debug, Serialize)]
pub struct SearchPage {
    /// Best-first bm25 hits.
    pub items: Vec<SearchHitDto>,
    /// Always `null`: search has no cursor.
    pub next: Option<String>,
}

/// One bm25 search hit with the full current item.
#[derive(Debug, Serialize)]
pub struct SearchHitDto {
    /// The matching item, read fresh from the store.
    pub item: Item,
    /// A body fragment surrounding the match.
    pub snippet: String,
    /// Relevance score (higher is better).
    pub score: f64,
}

/// `GET /api/v1/items/{id}/content`.
#[derive(Debug, Serialize)]
pub struct ContentResponse {
    /// The original, raw HTML.
    pub html: String,
    /// The readable plain-text rendering.
    pub text: String,
    /// Number of words in `text`.
    pub word_count: u32,
}

impl From<Content> for ContentResponse {
    fn from(content: Content) -> Self {
        Self {
            html: content.html,
            text: content.text,
            word_count: content.word_count,
        }
    }
}
