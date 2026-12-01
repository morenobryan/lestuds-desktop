//! JSON request and response payloads for the capture contract.
//!
//! Response types are deliberately small wrappers around the store's domain types.
//! `items` pages carry an opaque `next` cursor; search pages use the same envelope
//! but their entries are [`SearchHitDto`] values with a snippet and bm25 score.
//! The M4 freshness payloads expose runs, suggestions, verdicts and the unified
//! review queue without leaking store-only fields such as the dedup `url_key`.

use lestuds_core::{Item, ItemId, Medium, SectionId, SectionKind};
use lestuds_store::{
    Content, Run, RunId, RunKind, RunStatus, Suggestion, SuggestionId, SuggestionStatus, Verdict,
    VerdictAction, VerdictGrade, VerdictId, VerdictStatus,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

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

/// `POST /api/v1/runs` body. Task 3 adds command execution; for now creating a run
/// only records the attempt and leaves it `running`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateRunRequest {
    /// `refresh` or `audit`.
    pub kind: String,
    /// The section the command was invoked for.
    pub section_id: String,
}

/// `POST /api/v1/runs/{id}/finish` body.
#[derive(Debug, Deserialize)]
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
#[derive(Debug, Serialize)]
pub struct RunDto {
    /// Unique run identifier.
    pub id: RunId,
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

impl From<Run> for RunDto {
    fn from(run: Run) -> Self {
        Self {
            id: run.id,
            kind: run.kind,
            section_id: run.section_id,
            status: run.status,
            started_at: run.started_at,
            finished_at: run.finished_at,
            log_excerpt: run.log_excerpt,
            proposal_count: run.proposal_count,
        }
    }
}

/// One `items` entry in a `POST /api/v1/suggestions` body.
#[derive(Debug, Deserialize)]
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
    #[serde(default, rename = "discovered_at")]
    pub _discovered_at: Option<String>,
}

/// `POST /api/v1/suggestions` body.
///
/// When `run_id` is omitted an ad-hoc refresh run is created for `section_id`,
/// filled with the batch and finished immediately. With an explicit run,
/// `section_id` defaults to that run's section.
#[derive(Debug, Deserialize)]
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
#[derive(Debug, Serialize)]
pub struct SuggestionBatchResponse {
    /// The recorded rows, in submission order.
    pub items: Vec<SuggestionDto>,
}

/// A stored refresh proposal.
#[derive(Debug, Serialize)]
pub struct SuggestionDto {
    /// Unique suggestion identifier.
    pub id: SuggestionId,
    /// The producing run.
    pub run_id: RunId,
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

impl From<Suggestion> for SuggestionDto {
    fn from(suggestion: Suggestion) -> Self {
        Self {
            id: suggestion.id,
            run_id: suggestion.run_id,
            section_id: suggestion.section_id,
            url: suggestion.url,
            title: suggestion.title,
            medium: suggestion.medium,
            est_minutes: suggestion.est_minutes,
            rationale: suggestion.rationale,
            source: suggestion.source,
            status: suggestion.status,
            existing_item_id: suggestion.existing_item_id,
            created_at: suggestion.created_at,
        }
    }
}

/// `POST /api/v1/suggestions/{id}/accept` response.
#[derive(Debug, Serialize)]
pub struct AcceptedSuggestion {
    /// The item created (or linked) by acceptance.
    pub item_id: ItemId,
}

/// A suggestion in the unified review queue, with display-only fields.
#[derive(Debug, Serialize)]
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
#[derive(Debug, Deserialize)]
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
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmitAuditRequest {
    /// The running audit run producing these verdicts.
    pub run_id: String,
    /// The findings to record.
    pub verdicts: Vec<VerdictInput>,
}

/// `POST /api/v1/audits` response, one entry per submitted verdict.
#[derive(Debug, Serialize)]
pub struct VerdictBatchResponse {
    /// The recorded rows, in submission order.
    pub items: Vec<VerdictDto>,
}

/// A stored audit finding.
#[derive(Debug, Serialize)]
pub struct VerdictDto {
    /// Unique verdict identifier.
    pub id: VerdictId,
    /// The producing run.
    pub run_id: RunId,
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

impl From<Verdict> for VerdictDto {
    fn from(verdict: Verdict) -> Self {
        Self {
            id: verdict.id,
            run_id: verdict.run_id,
            item_id: verdict.item_id,
            grade: verdict.grade,
            reason: verdict.reason,
            replacement_url: verdict.replacement_url,
            proposed_action: verdict.proposed_action,
            status: verdict.status,
            created_at: verdict.created_at,
        }
    }
}

/// `POST /api/v1/verdicts/{id}/accept` body.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptVerdictRequest {
    /// Required to be `true` when the verdict proposes deletion.
    #[serde(default)]
    pub confirm: bool,
}

/// `POST /api/v1/verdicts/{id}/accept` response.
#[derive(Debug, Serialize)]
pub struct AcceptedVerdict {
    /// The replacement item created by a `replace` verdict; `null` otherwise.
    pub item_id: Option<ItemId>,
}

/// A verdict in the unified review queue, with display-only fields.
#[derive(Debug, Serialize)]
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
#[derive(Debug, Serialize)]
pub struct ReviewQueueDto {
    /// Pending refresh proposals.
    pub suggestions: Vec<ReviewSuggestionDto>,
    /// Pending audit findings.
    pub verdicts: Vec<ReviewVerdictDto>,
}
