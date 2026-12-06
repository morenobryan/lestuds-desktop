//! Route handlers mounted by the API router.

pub mod actions;
pub mod captures;
pub mod health;
pub mod items;
pub mod pair;
pub mod reviews;
pub mod runs;
pub mod sections;
pub mod suggestions;
pub mod verdicts;

use std::str::FromStr;

use lestuds_core::SectionId;
use lestuds_store::{RunId, SuggestionId, VerdictId};

use crate::error::ApiError;

/// Parse a section id from a path or query string.
pub fn parse_section_id(input: &str) -> Result<SectionId, ApiError> {
    SectionId::from_str(input)
        .map_err(|_| ApiError::bad_request("invalid_section", "section must be a UUID"))
}

/// Parse a run id from a path or query string.
pub fn parse_run_id(input: &str) -> Result<RunId, ApiError> {
    RunId::from_str(input)
        .map_err(|_| ApiError::bad_request("invalid_run_id", "run id must be a UUID"))
}

/// Parse a suggestion id from the path.
pub fn parse_suggestion_id(input: &str) -> Result<SuggestionId, ApiError> {
    SuggestionId::from_str(input)
        .map_err(|_| ApiError::bad_request("invalid_suggestion_id", "suggestion id must be a UUID"))
}

/// Parse a verdict id from the path.
pub fn parse_verdict_id(input: &str) -> Result<VerdictId, ApiError> {
    VerdictId::from_str(input)
        .map_err(|_| ApiError::bad_request("invalid_verdict_id", "verdict id must be a UUID"))
}
