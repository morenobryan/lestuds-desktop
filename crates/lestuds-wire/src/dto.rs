//! JSON request and response payloads for the capture contract.
//!
//! Ids minted by the store (runs, suggestions, verdicts) travel as plain UUID strings and
//! the store-owned enums are mirrored here with the same `snake_case` wire names.
//!
//! Response types are deliberately small wrappers around the store's domain types.
//! `items` pages carry an opaque `next` cursor; search pages use the same envelope
//! but their entries are [`SearchHit`] values with a snippet and bm25 score.
//! The M4 freshness payloads expose runs, suggestions, verdicts and the unified
//! review queue without leaking store-only fields such as the dedup `url_key`.

use lestuds_core::{Item, ItemId, Medium, Section, SectionId, SectionKind};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// `POST /api/v1/sections` body. `kind` defaults to evergreen.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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

/// `GET /api/v1/items` without `q`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemPage {
    /// The items in `(updated_at, id)` descending order.
    pub items: Vec<Item>,
    /// The cursor for the following page, or `null`.
    pub next: Option<String>,
}

/// `GET /api/v1/items?q=…`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchPage {
    /// Best-first bm25 hits.
    pub items: Vec<SearchHit>,
    /// Always `null`: search has no cursor.
    pub next: Option<String>,
}

/// One bm25 search hit with the full current item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    /// The matching item, read fresh from the store.
    pub item: Item,
    /// A body fragment surrounding the match.
    pub snippet: String,
    /// Relevance score (higher is better).
    pub score: f64,
}

/// `GET /api/v1/items/{id}/content`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentResponse {
    /// The original, raw HTML.
    pub html: String,
    /// The readable plain-text rendering.
    pub text: String,
    /// Number of words in `text`.
    pub word_count: u32,
}

/// What a run asks a command to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// Propose new reading.
    Refresh,
    /// Judge existing items.
    Audit,
}

/// The lifecycle state of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// The command is still executing.
    Running,
    /// The command completed.
    Finished,
    /// The command failed.
    Failed,
}

/// Where a proposed suggestion sits in the review flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionStatus {
    /// Awaiting a decision.
    Pending,
    /// Accepted into the library.
    Accepted,
    /// Rejected by the reader.
    Rejected,
    /// Already in the library.
    Duplicate,
}

/// How current an item is according to an audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictGrade {
    /// Still current.
    Fresh,
    /// Aging but usable.
    Dated,
    /// Replaced by something newer.
    Superseded,
    /// No longer reachable.
    Broken,
}

/// What accepting the verdict should do to the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictAction {
    /// Leave the item alone.
    None,
    /// Archive the item.
    Archive,
    /// Delete the item.
    Delete,
    /// Replace it with another URL.
    Replace,
}

/// Where a verdict sits in the review flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictStatus {
    /// Awaiting a decision.
    Pending,
    /// Accepted and applied.
    Accepted,
    /// Dismissed by the reader.
    Dismissed,
}

/// `POST /api/v1/items/{id}/triage` body. Exactly one section selector is required.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TriageRequest {
    /// Existing non-archived section by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    /// Section by name, created at the end when it does not exist yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_name: Option<String>,
    /// Optional estimate applied while triaging.
    #[serde(default)]
    pub est_minutes: Option<u32>,
}

/// `POST /api/v1/items/{id}/triage` response: the item plus the stored section.
///
/// The section is flattened beside the item fields so existing clients that read
/// the item shape keep working, while the CLI can print the server-resolved lane
/// name (which may differ from the requested spelling).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriageResponse {
    /// The updated item.
    #[serde(flatten)]
    pub item: Item,
    /// The existing or newly created section, with its canonical name.
    pub section: Section,
}

/// `POST /api/v1/runs` body. Task 3 adds command execution; for now creating a run
/// only records the attempt and leaves it `running`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRunRequest {
    /// `refresh` or `audit`.
    pub kind: String,
    /// The section the command was invoked for.
    pub section_id: String,
}

/// `POST /api/v1/runs/{id}/finish` body.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishRunRequest {
    /// Terminal status: `finished` or `failed`.
    pub status: String,
    /// A bounded tail of the command's output.
    #[serde(default)]
    pub log_excerpt: Option<String>,
    /// How many proposals the command reported; defaults to zero.
    #[serde(default)]
    pub proposal_count: u32,
}

/// `GET /api/v1/runs` and `GET /api/v1/audits` entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunDto {
    /// Unique run identifier.
    pub id: String,
    /// Refresh or audit.
    pub kind: RunKind,
    /// The section the command was invoked for.
    pub section_id: SectionId,
    /// Lifecycle status.
    pub status: RunStatus,
    /// When the run started.
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    /// When the run reached its terminal status.
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// A bounded tail of the command's output.
    pub log_excerpt: Option<String>,
    /// How many proposals the command reported.
    pub proposal_count: u32,
}

/// One `items` entry in a `POST /api/v1/suggestions` body.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestionInput {
    /// The proposed source URL; canonicalized by the store.
    pub url: String,
    /// A non-empty display title.
    pub title: String,
    /// The proposed medium; parsed into the domain enum by the handler so an
    /// unknown value uses the same `invalid_suggestion` code as other domain
    /// validation.
    pub medium: String,
    /// Optional reading estimate greater than zero.
    #[serde(default)]
    pub est_minutes: Option<u32>,
    /// A non-empty explanation of why this is worth reading.
    pub rationale: String,
    /// Optional provenance supplied by the command.
    #[serde(default)]
    pub source: Option<String>,
    /// Accepted for forward compatibility; the store timestamps discovery itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered_at: Option<String>,
}

/// `POST /api/v1/suggestions` body.
///
/// When `run_id` is omitted an ad-hoc refresh run is created for `section_id`,
/// filled with the batch and finished immediately. With an explicit run,
/// `section_id` defaults to that run's section.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitSuggestionsRequest {
    /// An existing running refresh run, if the caller already opened one.
    #[serde(default)]
    pub run_id: Option<String>,
    /// The target section; required for the ad-hoc path.
    #[serde(default)]
    pub section_id: Option<String>,
    /// The proposals to record.
    pub items: Vec<SuggestionInput>,
}

/// `POST /api/v1/suggestions` response, one entry per submitted item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestionBatchResponse {
    /// The recorded rows, in submission order.
    pub items: Vec<SuggestionDto>,
}

/// A stored refresh proposal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestionDto {
    /// Unique suggestion identifier.
    pub id: String,
    /// The producing run.
    pub run_id: String,
    /// The section it proposes for.
    pub section_id: SectionId,
    /// The canonical URL.
    pub url: String,
    /// The proposed title.
    pub title: String,
    /// The proposed medium.
    pub medium: Medium,
    /// The proposed reading estimate.
    pub est_minutes: Option<u32>,
    /// Why it is worth reading.
    pub rationale: String,
    /// Optional provenance supplied by the command.
    pub source: Option<String>,
    /// Review status: `pending`, `accepted`, `rejected` or `duplicate`.
    pub status: SuggestionStatus,
    /// The stored item this suggestion resolved to, if any.
    pub existing_item_id: Option<ItemId>,
    /// When the proposal was recorded.
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// `POST /api/v1/suggestions/{id}/accept` response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcceptedSuggestion {
    /// The item created (or linked) by acceptance.
    pub item_id: ItemId,
}

/// A suggestion in the unified review queue, with display-only fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewSuggestionDto {
    /// The proposal itself.
    #[serde(flatten)]
    pub suggestion: SuggestionDto,
    /// The section's display name, when it is still available.
    pub section_name: Option<String>,
    /// The title of the existing item a duplicate resolved to, if any.
    pub existing_item_title: Option<String>,
}

/// One `verdicts` entry in a `POST /api/v1/audits` body.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerdictInput {
    /// The existing item being judged.
    pub item_id: String,
    /// `fresh`, `dated`, `superseded` or `broken`.
    pub grade: String,
    /// A non-empty explanation.
    pub reason: String,
    /// The replacement URL; required for `replace`.
    #[serde(default)]
    pub replacement_url: Option<String>,
    /// `none`, `archive`, `delete` or `replace`.
    pub proposed_action: String,
}

/// `POST /api/v1/audits` body.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitAuditRequest {
    /// The running audit run producing these verdicts.
    pub run_id: String,
    /// The findings to record.
    pub verdicts: Vec<VerdictInput>,
}

/// `POST /api/v1/audits` response, one entry per submitted verdict.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerdictBatchResponse {
    /// The recorded rows, in submission order.
    pub items: Vec<VerdictDto>,
}

/// A stored audit finding.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerdictDto {
    /// Unique verdict identifier.
    pub id: String,
    /// The producing run.
    pub run_id: String,
    /// The item being judged.
    pub item_id: ItemId,
    /// The freshness grade.
    pub grade: VerdictGrade,
    /// Why the grade was given.
    pub reason: String,
    /// The canonical replacement URL for a `replace` action.
    pub replacement_url: Option<String>,
    /// The proposed disposition.
    pub proposed_action: VerdictAction,
    /// Review status: `pending`, `accepted` or `dismissed`.
    pub status: VerdictStatus,
    /// When the finding was recorded.
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// `POST /api/v1/verdicts/{id}/accept` body.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptVerdictRequest {
    /// Required to be `true` when the verdict proposes deletion.
    #[serde(default)]
    pub confirm: bool,
}

/// `POST /api/v1/verdicts/{id}/accept` response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcceptedVerdict {
    /// The replacement item created by a `replace` verdict; `null` otherwise.
    pub item_id: Option<ItemId>,
}

/// A verdict in the unified review queue, with display-only fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewVerdictDto {
    /// The finding itself.
    #[serde(flatten)]
    pub verdict: VerdictDto,
    /// The section of the judged item, when it is still available.
    pub section_name: Option<String>,
    /// The judged item's title, when the item still exists.
    pub item_title: Option<String>,
}

/// `GET /api/v1/reviews` response: pending suggestions and verdicts, oldest first.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReviewQueueDto {
    /// Pending refresh proposals.
    pub suggestions: Vec<ReviewSuggestionDto>,
    /// Pending audit findings.
    pub verdicts: Vec<ReviewVerdictDto>,
}
