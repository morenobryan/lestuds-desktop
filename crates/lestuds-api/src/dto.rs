//! JSON payloads for the capture contract.
//!
//! The request and response types live in [`lestuds_wire`] so the CLI and MCP client
//! share one definition; this module re-exports them, adds the server-only `?force`
//! query, and converts the store's domain types into their wire shapes (the store
//! types and the wire types are both foreign here, so these are functions rather than
//! `From` impls).

use lestuds_store::{
    Content, Run, RunKind, RunStatus, Suggestion, SuggestionStatus, Verdict, VerdictAction,
    VerdictGrade, VerdictStatus,
};
use lestuds_wire as wire;
use serde::Deserialize;

pub use lestuds_wire::{
    AcceptVerdictRequest, AcceptedSuggestion, AcceptedVerdict, CaptureRequest, ContentResponse,
    CreateRunRequest, CreateSectionRequest, FinishRunRequest, ItemPage, ReviewQueueDto,
    ReviewSuggestionDto, ReviewVerdictDto, RunDto, SearchHit, SearchPage, SubmitAuditRequest,
    SubmitSuggestionsRequest, SuggestionBatchResponse, SuggestionDto, SuggestionInput,
    VerdictBatchResponse, VerdictDto, VerdictInput,
};

/// `?force=true` on a capture returns and re-arms the existing duplicate.
#[derive(Debug, Default, Deserialize)]
pub struct ForceQuery {
    /// Whether a duplicate should be returned instead of a `409`.
    #[serde(default)]
    pub force: bool,
}

/// The wire shape of stored page content.
pub fn content_response(content: Content) -> ContentResponse {
    ContentResponse {
        html: content.html,
        text: content.text,
        word_count: content.word_count,
    }
}

/// The wire shape of a freshness run.
pub fn run_dto(run: Run) -> RunDto {
    RunDto {
        id: run.id.to_string(),
        kind: match run.kind {
            RunKind::Refresh => wire::RunKind::Refresh,
            RunKind::Audit => wire::RunKind::Audit,
        },
        section_id: run.section_id,
        status: match run.status {
            RunStatus::Running => wire::RunStatus::Running,
            RunStatus::Finished => wire::RunStatus::Finished,
            RunStatus::Failed => wire::RunStatus::Failed,
        },
        started_at: run.started_at,
        finished_at: run.finished_at,
        log_excerpt: run.log_excerpt,
        proposal_count: run.proposal_count,
    }
}

/// The wire shape of a stored refresh proposal.
pub fn suggestion_dto(suggestion: Suggestion) -> SuggestionDto {
    SuggestionDto {
        id: suggestion.id.to_string(),
        run_id: suggestion.run_id.to_string(),
        section_id: suggestion.section_id,
        url: suggestion.url,
        title: suggestion.title,
        medium: suggestion.medium,
        est_minutes: suggestion.est_minutes,
        rationale: suggestion.rationale,
        source: suggestion.source,
        status: match suggestion.status {
            SuggestionStatus::Pending => wire::SuggestionStatus::Pending,
            SuggestionStatus::Accepted => wire::SuggestionStatus::Accepted,
            SuggestionStatus::Rejected => wire::SuggestionStatus::Rejected,
            SuggestionStatus::Duplicate => wire::SuggestionStatus::Duplicate,
        },
        existing_item_id: suggestion.existing_item_id,
        created_at: suggestion.created_at,
    }
}

/// The wire shape of a stored audit finding.
pub fn verdict_dto(verdict: Verdict) -> VerdictDto {
    VerdictDto {
        id: verdict.id.to_string(),
        run_id: verdict.run_id.to_string(),
        item_id: verdict.item_id,
        grade: match verdict.grade {
            VerdictGrade::Fresh => wire::VerdictGrade::Fresh,
            VerdictGrade::Dated => wire::VerdictGrade::Dated,
            VerdictGrade::Superseded => wire::VerdictGrade::Superseded,
            VerdictGrade::Broken => wire::VerdictGrade::Broken,
        },
        reason: verdict.reason,
        replacement_url: verdict.replacement_url,
        proposed_action: match verdict.proposed_action {
            VerdictAction::None => wire::VerdictAction::None,
            VerdictAction::Archive => wire::VerdictAction::Archive,
            VerdictAction::Delete => wire::VerdictAction::Delete,
            VerdictAction::Replace => wire::VerdictAction::Replace,
        },
        status: match verdict.status {
            VerdictStatus::Pending => wire::VerdictStatus::Pending,
            VerdictStatus::Accepted => wire::VerdictStatus::Accepted,
            VerdictStatus::Dismissed => wire::VerdictStatus::Dismissed,
        },
        created_at: verdict.created_at,
    }
}
