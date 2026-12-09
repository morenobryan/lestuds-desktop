//! The Review screen.

use lestuds_core::Medium;
use lestuds_store::{VerdictAction, VerdictGrade};
use serde::Serialize;

use super::{duration_label, Hint, Segment};
use crate::app::view_state::Tone;
use crate::app::AppState;
use crate::controller::{ReviewTab, RunNotice};
use crate::{SuggestionRow, VerdictRow};

/// A visible link target attached to a review row.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct LinkTarget {
    /// Short description of what the URL points at.
    pub label: &'static str,
    /// The URL opened in the system browser.
    pub url: String,
    /// The composed line shown to the user: `label: url`.
    pub text: String,
}

impl LinkTarget {
    fn new(label: &'static str, url: String) -> Self {
        let text = format!("{label}: {url}");
        Self { label, url, text }
    }
}

/// The run line's colour role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunTone {
    /// Still executing.
    Running,
    /// Finished.
    Finished,
    /// Failed, or could not start.
    Failed,
}

/// The refresh/audit run banner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    /// One line, such as `Finished finding new items for Study: 2 proposals`.
    pub message: String,
    /// Colour role.
    pub tone: RunTone,
    /// The bounded output tail.
    pub log_tail: Option<String>,
}

/// The command buttons for the chosen lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewTrigger {
    /// `"For Study:"`.
    pub caption: String,
    /// One muted line saying what each button asks for.
    pub explanation: String,
}

/// One pending refresh suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionCard {
    /// The suggestion.
    pub id: String,
    /// The proposal's title.
    pub title: String,
    /// The lane name.
    pub lane: String,
    /// The lane's line colour index.
    pub lane_colour: Option<u8>,
    /// `"Article"`, `"Paper"` and so on.
    pub kind: String,
    /// The proposed kind, for its icon.
    pub medium: Medium,
    /// The estimate: `"12 min"`, or an em dash while unknown.
    pub length: String,
    /// Where it came from: the source, or an em dash.
    pub from: String,
    /// The rationale.
    pub body: String,
    /// Links with an Open button each.
    pub links: Vec<LinkTarget>,
    /// Whether the card is selected.
    pub selected: bool,
    /// `Accept`.
    pub accept_label: String,
    /// `Reject`.
    pub reject_label: String,
    /// The selected row's accept chip: `a accept`.
    pub accept: Hint,
    /// The selected row's reject chip: `r reject`.
    pub reject: Hint,
    /// Whether accepting deletes or archives, so its chip keeps its words at every width.
    pub destructive: bool,
    /// Always `None` for suggestions.
    pub confirm_line: Option<String>,
}

/// One pending audit verdict.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerdictCard {
    /// The verdict.
    pub id: String,
    /// The audited item's title.
    pub title: String,
    /// The lane name, or `"No lane"`.
    pub lane: String,
    /// The lane's line colour index; `None` for `"No lane"`.
    pub lane_colour: Option<u8>,
    /// How current the audit found the item: `"Dated"`.
    pub kind: String,
    /// What accepting would do: `"Suggests replacing"`.
    pub from: String,
    /// The reason.
    pub body: String,
    /// Links with an Open button each.
    pub links: Vec<LinkTarget>,
    /// Whether the card is selected.
    pub selected: bool,
    /// `Accept` or `Confirm delete`.
    pub accept_label: String,
    /// `Dismiss`.
    pub reject_label: String,
    /// The selected row's accept chip: `a delete…`, `a confirm delete`.
    pub accept: Hint,
    /// The selected row's dismiss chip: `r dismiss`.
    pub reject: Hint,
    /// Whether accepting deletes or archives, so its chip keeps its words at every width.
    pub destructive: bool,
    /// The delete confirmation line, while armed.
    pub confirm_line: Option<String>,
}

/// The table's column heads. Verdicts have no length, so theirs is absent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewColumns {
    /// `"Title"`.
    pub title: String,
    /// `"Lane"`.
    pub lane: String,
    /// `"Kind"` for suggestions, `"Finding"` for verdicts.
    pub kind: String,
    /// `"Length"`, absent on the Verdicts tab.
    pub length: Option<String>,
    /// `"From"` for suggestions, `"Proposes"` for verdicts.
    pub from: String,
    /// `"Decision"`.
    pub decision: String,
}

/// Everything the Review screen draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewView {
    /// `"Review"`.
    pub heading: String,
    /// The column heads for the visible tab.
    pub columns: ReviewColumns,
    /// `"Find new items"`.
    pub refresh_label: String,
    /// `"Check for outdated"`.
    pub audit_label: String,
    /// `"Open"`.
    pub open_label: String,
    /// `"Suggestions (2)"`.
    pub suggestions_tab_label: String,
    /// `"Verdicts (0)"`.
    pub verdicts_tab_label: String,
    /// The visible tab.
    pub tab: ReviewTab,
    /// `"2 pending in this lane view"`.
    pub pending_line: String,
    /// All plus one per lane.
    pub filters: Vec<Segment>,
    /// The command buttons, once a lane is chosen.
    pub trigger: Option<ReviewTrigger>,
    /// What to say while no lane is chosen.
    pub choose_lane_caption: String,
    /// The session error.
    pub error: Option<String>,
    /// The review notice.
    pub notice: Option<String>,
    /// How to colour [`ReviewView::notice`].
    pub notice_tone: Tone,
    /// The run banner.
    pub run: Option<RunView>,
    /// Pending suggestions under the lane filter.
    pub suggestions: Vec<SuggestionCard>,
    /// Names the cards (suggestions and verdicts together); see `LibraryView::rows_key`.
    pub rows_key: String,
    /// The selected suggestion, kept out of `suggestions`.
    pub selected_suggestion_id: Option<String>,
    /// The selected verdict, kept out of `verdicts`.
    pub selected_verdict_id: Option<String>,
    /// Pending verdicts under the lane filter.
    pub verdicts: Vec<VerdictCard>,
    /// Shown when the visible tab is empty.
    pub empty_message: Option<String>,
    /// The key legend.
    pub hints: Vec<Hint>,
}

/// Links shown for a proposal: its source URL.
#[must_use]
pub fn suggestion_links(row: &SuggestionRow) -> Vec<LinkTarget> {
    vec![LinkTarget::new("Proposal", row.suggestion.url.clone())]
}

/// Links shown for an audit finding: the audited item and, only for a
/// `replace` action, the replacement URL. Stored replacement URLs on other
/// actions are legacy data and are not actionable.
#[must_use]
pub fn verdict_links(row: &VerdictRow) -> Vec<LinkTarget> {
    let mut links = Vec::new();
    if let Some(url) = &row.item_url {
        links.push(LinkTarget::new("Audited item", url.clone()));
    }
    if row.verdict.proposed_action == VerdictAction::Replace {
        if let Some(url) = &row.verdict.replacement_url {
            links.push(LinkTarget::new("Replacement", url.clone()));
        }
    }
    links
}

/// Keep a stored log tail readable without making one run dominate the view.
#[must_use]
pub fn log_tail(log: &str) -> String {
    const LIMIT: usize = 2_000;
    if log.len() <= LIMIT {
        return log.to_owned();
    }
    let mut start = log.len() - LIMIT;
    while start < log.len() && !log.is_char_boundary(start) {
        start += 1;
    }
    log.get(start..).map_or_else(String::new, str::to_owned)
}

fn run_view(run: &RunNotice) -> RunView {
    RunView {
        message: run.message(),
        tone: match run {
            RunNotice::Running { .. } => RunTone::Running,
            RunNotice::Finished { .. } => RunTone::Finished,
            RunNotice::Failed { .. } | RunNotice::Error { .. } => RunTone::Failed,
        },
        log_tail: run.log().map(log_tail),
    }
}

impl AppState {
    // One declarative pass over both tabs, as the GPUI view was.
    #[allow(clippy::too_many_lines)]
    pub(super) fn review_view(&self) -> ReviewView {
        let controller = &self.controller;
        let state = controller.review();
        let suggestions = controller.review_suggestions();
        let verdicts = controller.review_verdicts();

        let mut filters = vec![Segment::new("All", state.section_filter.is_none(), "")];
        filters.extend(
            controller
                .sections()
                .iter()
                .enumerate()
                .map(|(position, section)| {
                    Segment::new(
                        section.name.clone(),
                        state.section_filter == Some(section.id),
                        section.id.to_string(),
                    )
                    .with_colour(crate::theme::lane_colour(section, position))
                }),
        );

        let suggestion_cards: Vec<SuggestionCard> = suggestions
            .iter()
            .map(|row| SuggestionCard {
                id: row.suggestion.id.to_string(),
                title: row.suggestion.title.clone(),
                lane: row.section_name.clone(),
                lane_colour: controller.lane_colour_of_id(row.suggestion.section_id),
                kind: crate::medium_label(row.suggestion.medium).to_owned(),
                medium: row.suggestion.medium,
                length: row
                    .suggestion
                    .est_minutes
                    .map_or_else(|| "—".to_owned(), duration_label),
                from: row
                    .suggestion
                    .source
                    .clone()
                    .unwrap_or_else(|| "—".to_owned()),
                body: row.suggestion.rationale.clone(),
                links: suggestion_links(row),
                selected: state.selected_suggestion == Some(row.suggestion.id),
                accept_label: "Accept".to_owned(),
                reject_label: "Reject".to_owned(),
                accept: Hint::new("a", "accept"),
                reject: Hint::new("r", "reject"),
                destructive: false,
                confirm_line: None,
            })
            .collect();
        let verdict_cards: Vec<VerdictCard> = verdicts
            .iter()
            .map(|row| {
                let id = row.verdict.id;
                let selected = state.selected_verdict == Some(id);
                let action = row.verdict.proposed_action;
                let confirm = selected
                    && matches!(action, VerdictAction::Delete | VerdictAction::Archive)
                    && state.confirm_delete_for == Some(id);
                let accept_label = match (confirm, action) {
                    (true, VerdictAction::Archive) => "Confirm archive",
                    (true, _) => "Confirm delete",
                    (false, VerdictAction::Delete) => "Delete…",
                    (false, VerdictAction::Archive) => "Archive…",
                    (false, VerdictAction::Replace) => "Replace",
                    (false, VerdictAction::None) => "Keep",
                }
                .to_owned();
                VerdictCard {
                    id: id.to_string(),
                    title: row.item_title.clone(),
                    lane: row
                        .section_name
                        .clone()
                        .unwrap_or_else(|| "No lane".to_owned()),
                    lane_colour: row
                        .section_id
                        .and_then(|id| controller.lane_colour_of_id(id)),
                    kind: grade_label(row.verdict.grade).to_owned(),
                    from: action_label(action).to_owned(),
                    body: row.verdict.reason.clone(),
                    links: verdict_links(row),
                    selected,
                    accept_label: accept_label.clone(),
                    reject_label: "Dismiss".to_owned(),
                    accept: Hint::new("a", &accept_label.to_lowercase()),
                    reject: Hint::new("r", "dismiss"),
                    destructive: matches!(action, VerdictAction::Delete | VerdictAction::Archive),
                    confirm_line: confirm.then(|| {
                        if action == VerdictAction::Archive {
                            "Archive needs confirmation: press a or click Confirm archive again."
                        } else {
                            "Delete needs confirmation: press a or click Confirm delete again."
                        }
                        .to_owned()
                    }),
                }
            })
            .collect();

        let empty_message = match state.tab {
            ReviewTab::Suggestions => suggestion_cards.is_empty().then(|| {
                "No pending suggestions for this lane. Configure a refresh command for \
                 this lane in Settings, then press Find new items."
                    .to_owned()
            }),
            ReviewTab::Verdicts => verdict_cards.is_empty().then(|| {
                "No pending verdicts for this lane. Configure an audit command for \
                 this lane in Settings, then press Check for outdated."
                    .to_owned()
            }),
        };

        ReviewView {
            heading: "Review".to_owned(),
            rows_key: String::new(),
            selected_suggestion_id: None,
            selected_verdict_id: None,
            columns: match state.tab {
                ReviewTab::Suggestions => ReviewColumns {
                    title: "Title".to_owned(),
                    lane: "Lane".to_owned(),
                    kind: "Kind".to_owned(),
                    length: Some("Length".to_owned()),
                    from: "From".to_owned(),
                    decision: "Decision".to_owned(),
                },
                ReviewTab::Verdicts => ReviewColumns {
                    title: "Title".to_owned(),
                    lane: "Lane".to_owned(),
                    kind: "Finding".to_owned(),
                    length: None,
                    from: "Proposes".to_owned(),
                    decision: "Decision".to_owned(),
                },
            },
            refresh_label: "Find new items".to_owned(),
            audit_label: "Check for outdated".to_owned(),
            open_label: "Open".to_owned(),
            suggestions_tab_label: format!(
                "Suggestions ({})",
                controller.review_suggestion_count()
            ),
            verdicts_tab_label: format!("Verdicts ({})", controller.review_verdict_count()),
            tab: state.tab,
            pending_line: format!("{} to review", controller.review_pending_count()),
            filters,
            trigger: controller.review_section().map(|section| ReviewTrigger {
                caption: format!("For {}:", section.name),
                explanation: "Find new items asks your refresh command for suggestions; \
                              Check for outdated asks your audit command which items are stale."
                    .to_owned(),
            }),
            choose_lane_caption: "Pick a lane to look for new items or check for outdated ones."
                .to_owned(),
            error: controller.error().map(str::to_owned),
            // The armed row carries its own confirmation line; do not say it twice.
            notice: if state.tab == ReviewTab::Verdicts
                && verdict_cards.iter().any(|card| card.confirm_line.is_some())
            {
                None
            } else {
                state.notice.clone()
            },
            notice_tone: if state.notice_confirmed {
                Tone::Notice
            } else {
                Tone::Info
            },
            run: state.run.as_ref().map(run_view),
            suggestions: suggestion_cards,
            verdicts: verdict_cards,
            empty_message,
            hints: {
                // On Verdicts, `a` does what the selected card's button says.
                let (accept, reject) = match state.tab {
                    ReviewTab::Suggestions => ("accept", "reject"),
                    ReviewTab::Verdicts => (
                        verdicts
                            .iter()
                            .find(|row| state.selected_verdict == Some(row.verdict.id))
                            .map_or("accept", |row| match row.verdict.proposed_action {
                                VerdictAction::Delete => "delete",
                                VerdictAction::Archive => "archive",
                                VerdictAction::Replace => "replace",
                                VerdictAction::None => "keep",
                            }),
                        "dismiss",
                    ),
                };
                [
                    Hint::new("j/k", "move"),
                    Hint::new("a", accept),
                    Hint::new("r", reject),
                    Hint::new("Esc", "back"),
                ]
                .into_iter()
                .collect()
            },
        }
    }
}

/// Plain wording for how current an audit found an item.
const fn grade_label(grade: VerdictGrade) -> &'static str {
    match grade {
        VerdictGrade::Fresh => "Up to date",
        VerdictGrade::Dated => "Dated",
        VerdictGrade::Superseded => "Outdated",
        VerdictGrade::Broken => "Broken",
    }
}

/// Plain wording for what accepting a verdict would do.
const fn action_label(action: VerdictAction) -> &'static str {
    match action {
        VerdictAction::None => "Suggests keeping it",
        VerdictAction::Archive => "Suggests archiving",
        VerdictAction::Delete => "Suggests deleting",
        VerdictAction::Replace => "Suggests replacing",
    }
}

#[cfg(test)]
mod link_tests {
    use super::{suggestion_links, verdict_links, LinkTarget};
    use crate::{SuggestionRow, VerdictRow};
    use lestuds_core::{ItemId, Medium};
    use lestuds_store::{
        RunId, Suggestion, SuggestionId, SuggestionStatus, Verdict, VerdictAction, VerdictGrade,
        VerdictId, VerdictStatus,
    };
    use time::OffsetDateTime;

    fn verdict_row(
        action: VerdictAction,
        replacement: Option<&str>,
        item_url: Option<&str>,
    ) -> VerdictRow {
        VerdictRow {
            verdict: Verdict {
                id: VerdictId::new(),
                run_id: RunId::new(),
                item_id: ItemId::new(),
                grade: VerdictGrade::Dated,
                reason: "reason".to_owned(),
                replacement_url: replacement.map(str::to_owned),
                proposed_action: action,
                status: VerdictStatus::Pending,
                created_at: OffsetDateTime::UNIX_EPOCH,
            },
            section_id: None,
            section_name: None,
            item_title: "Item".to_owned(),
            item_url: item_url.map(str::to_owned),
        }
    }

    fn suggestion_row(url: &str) -> SuggestionRow {
        SuggestionRow {
            suggestion: Suggestion {
                id: SuggestionId::new(),
                run_id: RunId::new(),
                section_id: lestuds_core::SectionId::new(),
                url: url.to_owned(),
                url_key: url.to_owned(),
                title: "Proposal".to_owned(),
                medium: Medium::Article,
                est_minutes: None,
                rationale: "reason".to_owned(),
                source: None,
                status: SuggestionStatus::Pending,
                existing_item_id: None,
                created_at: OffsetDateTime::UNIX_EPOCH,
            },
            section_name: "Lane".to_owned(),
        }
    }

    #[test]
    fn a_proposal_row_links_its_source_url() {
        assert_eq!(
            suggestion_links(&suggestion_row("https://example.test/proposal")),
            vec![LinkTarget::new(
                "Proposal",
                "https://example.test/proposal".to_owned()
            )]
        );
    }

    #[test]
    fn a_verdict_row_links_the_item_and_only_replace_adds_the_replacement() {
        assert_eq!(
            verdict_links(&verdict_row(
                VerdictAction::Replace,
                Some("https://example.test/replacement"),
                Some("https://example.test/item"),
            )),
            vec![
                LinkTarget::new("Audited item", "https://example.test/item".to_owned()),
                LinkTarget::new("Replacement", "https://example.test/replacement".to_owned()),
            ]
        );

        // A stored replacement URL on a non-replace action is not rendered.
        assert_eq!(
            verdict_links(&verdict_row(
                VerdictAction::Archive,
                Some("https://example.test/stale-replacement"),
                Some("https://example.test/item"),
            )),
            vec![LinkTarget::new(
                "Audited item",
                "https://example.test/item".to_owned()
            )]
        );
    }

    #[test]
    fn a_missing_item_url_leaves_only_the_replacement_link() {
        assert_eq!(
            verdict_links(&verdict_row(
                VerdictAction::Replace,
                Some("https://example.test/replacement"),
                None,
            )),
            vec![LinkTarget::new(
                "Replacement",
                "https://example.test/replacement".to_owned()
            )]
        );
    }
}
