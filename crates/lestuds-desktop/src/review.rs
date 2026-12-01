//! GPUI-free freshness review state over the shared store.
//!
//! Every decision goes through the store's own methods, so caps, dedup,
//! lane-tail insertion, archive/delete/replace rules and pending-only guards
//! are the same ones the HTTP API uses. This module only adds the display
//! fields the review view needs (section names and the audited item's title).

use std::collections::HashMap;
use std::sync::Arc;

use lestuds_core::{ItemId, Section, SectionId};
use lestuds_store::{
    ReviewFilter, Run, RunId, Store, StoreError, Suggestion, SuggestionId, Verdict, VerdictId,
};
use time::OffsetDateTime;

/// One pending suggestion plus its section display name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestionRow {
    /// The stored proposal.
    pub suggestion: Suggestion,
    /// The section's current display name.
    pub section_name: String,
}

/// One pending verdict plus the audited item's display fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerdictRow {
    /// The stored finding.
    pub verdict: Verdict,
    /// The section holding the audited item, when it still exists.
    pub section_id: Option<SectionId>,
    /// The section's current display name.
    pub section_name: Option<String>,
    /// The audited item's title, or a stable fallback if it disappeared.
    pub item_title: String,
}

/// The queue the review view renders, oldest row first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewSnapshot {
    /// Pending refresh proposals.
    pub suggestions: Vec<SuggestionRow>,
    /// Pending audit findings.
    pub verdicts: Vec<VerdictRow>,
}

impl ReviewSnapshot {
    /// The number of rows awaiting a decision across both tabs.
    #[must_use]
    pub const fn pending_count(&self) -> usize {
        self.suggestions.len() + self.verdicts.len()
    }

    /// Whether both tabs are empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.suggestions.is_empty() && self.verdicts.is_empty()
    }
}

/// A decision the view has prepared for a background task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecision {
    /// Accept a pending suggestion and create or link its item.
    AcceptSuggestion(SuggestionId),
    /// Reject a pending suggestion.
    RejectSuggestion(SuggestionId),
    /// Accept a pending verdict, with the store's delete confirmation flag.
    AcceptVerdict {
        /// The verdict to apply.
        id: VerdictId,
        /// Whether an explicit delete confirmation was given.
        confirm_delete: bool,
    },
    /// Dismiss a pending verdict without applying it.
    DismissVerdict(VerdictId),
}

impl ReviewDecision {
    /// Which tab the decision belongs to.
    #[must_use]
    pub const fn is_suggestion(self) -> bool {
        matches!(self, Self::AcceptSuggestion(_) | Self::RejectSuggestion(_))
    }

    /// The short notice shown after a successful decision.
    #[must_use]
    pub const fn success_notice(self) -> &'static str {
        match self {
            Self::AcceptSuggestion(_) => "Suggestion accepted",
            Self::RejectSuggestion(_) => "Suggestion rejected",
            Self::AcceptVerdict { .. } => "Verdict applied",
            Self::DismissVerdict(_) => "Verdict dismissed",
        }
    }
}

/// Review reads and decisions over one shared store handle.
#[derive(Clone)]
pub struct ReviewService {
    store: Arc<Store>,
}

impl ReviewService {
    /// Wrap the store the desktop session already opened.
    #[must_use]
    pub const fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    /// Load the pending queue with section and item display names.
    ///
    /// # Errors
    ///
    /// Returns a store error if the queue, sections or an audited item cannot
    /// be read.
    pub fn reviews(&self) -> Result<ReviewSnapshot, StoreError> {
        let queue = self.store.review_queue(ReviewFilter::Pending)?;
        let sections = self.store.list_sections()?;
        let names: HashMap<SectionId, &str> = sections
            .iter()
            .map(|section| (section.id, section.name.as_str()))
            .collect();

        let suggestions = queue
            .suggestions
            .into_iter()
            .map(|suggestion| SuggestionRow {
                section_name: names
                    .get(&suggestion.section_id)
                    .copied()
                    .unwrap_or("Unknown section")
                    .to_owned(),
                suggestion,
            })
            .collect();

        let mut verdicts = Vec::with_capacity(queue.verdicts.len());
        for verdict in queue.verdicts {
            let item = self.store.get_item(verdict.item_id)?;
            let (section_id, section_name, item_title) = match item {
                Some(item) => {
                    let section_id = item.section_id;
                    (
                        section_id,
                        section_id
                            .and_then(|id| names.get(&id).copied())
                            .map(str::to_owned),
                        item.title,
                    )
                }
                None => (None, None, "Item no longer exists".to_owned()),
            };
            verdicts.push(VerdictRow {
                verdict,
                section_id,
                section_name,
                item_title,
            });
        }

        Ok(ReviewSnapshot {
            suggestions,
            verdicts,
        })
    }

    /// Accept a pending suggestion.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Store::accept_suggestion`].
    pub fn accept_suggestion(
        &self,
        id: SuggestionId,
        now: OffsetDateTime,
    ) -> Result<ItemId, StoreError> {
        self.store.accept_suggestion(id, now)
    }

    /// Reject a pending suggestion.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Store::reject_suggestion`].
    pub fn reject_suggestion(&self, id: SuggestionId) -> Result<(), StoreError> {
        self.store.reject_suggestion(id)
    }

    /// Accept a pending verdict, requiring `confirm_delete` for deletes.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Store::accept_verdict`].
    pub fn accept_verdict(
        &self,
        id: VerdictId,
        confirm_delete: bool,
        now: OffsetDateTime,
    ) -> Result<Option<ItemId>, StoreError> {
        self.store.accept_verdict(id, confirm_delete, now)
    }

    /// Dismiss a pending verdict without applying it.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Store::dismiss_verdict`].
    pub fn dismiss_verdict(&self, id: VerdictId) -> Result<(), StoreError> {
        self.store.dismiss_verdict(id)
    }

    /// Read the current state of a run.
    ///
    /// # Errors
    ///
    /// Returns a store error if the run cannot be read.
    pub fn run(&self, id: RunId) -> Result<Option<Run>, StoreError> {
        self.store.get_run(id)
    }

    /// Apply a prepared decision, then return the display queue.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn decide(&self, decision: ReviewDecision, now: OffsetDateTime) -> Result<(), StoreError> {
        match decision {
            ReviewDecision::AcceptSuggestion(id) => {
                self.accept_suggestion(id, now)?;
            }
            ReviewDecision::RejectSuggestion(id) => self.reject_suggestion(id)?,
            ReviewDecision::AcceptVerdict { id, confirm_delete } => {
                self.accept_verdict(id, confirm_delete, now)?;
            }
            ReviewDecision::DismissVerdict(id) => self.dismiss_verdict(id)?,
        }
        Ok(())
    }
}

/// Display name lookup used by the controller when a section disappears.
impl ReviewService {
    /// The current sections, for filter controls and trigger targets.
    ///
    /// # Errors
    ///
    /// Returns a store error if the sections cannot be read.
    pub fn sections(&self) -> Result<Vec<Section>, StoreError> {
        self.store.list_sections()
    }
}
