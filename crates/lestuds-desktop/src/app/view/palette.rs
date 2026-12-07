//! The ⌘K palette overlay.

use serde::Serialize;

use super::Hint;
use crate::app::command::FieldId;
use crate::app::flow_delete::DeleteScope;
use crate::app::text::TextValue;
use crate::app::view_state::Tone;
use crate::app::AppState;
use crate::controller::{SearchPalettePhase, FILED_REFRESHING, SEARCH_PALETTE_HINTS};
use lestuds_store::{HIT_END, HIT_START};

/// The palette card's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// No query yet.
    Blank,
    /// Waiting for the debounced search.
    Searching,
    /// The query failed.
    Error,
    /// The query matched nothing.
    NoMatches,
    /// The last row was completed.
    NoMoreResults,
    /// At least one row.
    Results,
}

impl From<SearchPalettePhase> for Phase {
    fn from(value: SearchPalettePhase) -> Self {
        match value {
            SearchPalettePhase::Blank => Self::Blank,
            SearchPalettePhase::Searching => Self::Searching,
            SearchPalettePhase::Error => Self::Error,
            SearchPalettePhase::NoMatches => Self::NoMatches,
            SearchPalettePhase::NoMoreResults => Self::NoMoreResults,
            SearchPalettePhase::Results => Self::Results,
        }
    }
}

/// A stretch of a snippet, either matched text or the text around it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetRun {
    /// The text, without any match markers.
    pub text: String,
    /// Whether the search matched this text.
    pub hit: bool,
}

/// Split a store snippet at its private-use match markers. Literal `[` and `]` in the
/// article stay text. Text after an unterminated start marker counts as a hit (the
/// match was cut off); a stray end marker is dropped.
pub(super) fn snippet_runs(snippet: &str) -> Vec<SnippetRun> {
    let mut runs = Vec::new();
    let mut current = String::new();
    let mut hit = false;
    let mut flush = |text: &mut String, hit: bool| {
        if !text.is_empty() {
            runs.push(SnippetRun {
                text: std::mem::take(text),
                hit,
            });
        }
    };
    for c in snippet.chars() {
        match c {
            HIT_START => {
                flush(&mut current, hit);
                hit = true;
            }
            HIT_END => {
                flush(&mut current, hit);
                hit = false;
            }
            other => current.push(other),
        }
    }
    flush(&mut current, hit);
    runs
}

/// One result row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaletteRow {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// `"Study · Article · 12 min"`.
    pub meta: String,
    /// What precedes the lane in the meta line: `"Done · "`, `"Archived · "` or empty.
    pub meta_lead: String,
    /// The lane (or `Inbox`, or a dash) the line names.
    pub meta_lane: String,
    /// What follows the lane: `" · Article · 12 min"`.
    pub meta_tail: String,
    /// The lane's line colour index; `None` for the Inbox or an unfiled item.
    pub lane_colour: Option<u8>,
    /// The match fragment (or the title when there is none) as runs; matched terms
    /// are flagged so the front end can emphasise them.
    pub snippet_runs: Vec<SnippetRun>,
    /// Whether the row is selected.
    pub selected: bool,
}

/// Everything the palette overlay draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaletteView {
    /// The query field.
    pub query: TextValue,
    /// Shown while the query is empty.
    pub placeholder: String,
    /// `"3 results"`, `"searching…"` and so on.
    pub count_label: String,
    /// The card's state.
    pub phase: Phase,
    /// The results.
    pub rows: Vec<PaletteRow>,
    /// What to say when there are no rows.
    pub message: Option<String>,
    /// The palette or session error.
    pub error: Option<String>,
    /// The palette notice.
    pub notice: Option<String>,
    /// How to colour [`PaletteView::notice`]; palette notices are always warnings.
    pub notice_tone: Tone,
    /// The key legend.
    pub hints: Vec<Hint>,
    /// The caps heading above the results.
    pub results_caps: String,
    /// The footer buttons.
    pub open_label: Option<String>,
    /// See `open_label`.
    pub done_label: Option<String>,
    /// Delete for the selected result, with its confirmation.
    pub delete: Option<super::DeleteControl>,
    /// See `open_label`.
    pub close_label: String,
    /// The Escape key chip beside the count.
    pub esc_label: String,
}

impl AppState {
    pub(super) fn palette_view(&mut self) -> Option<PaletteView> {
        if !self.controller.search_palette_open() {
            return None;
        }
        let phase = self.controller.search_palette_phase();
        let palette = self.controller.search_palette();
        let count = palette.rows.len();
        let count_label = match phase {
            SearchPalettePhase::Blank => String::new(),
            SearchPalettePhase::Searching => "searching…".to_owned(),
            SearchPalettePhase::Error => "search failed".to_owned(),
            SearchPalettePhase::NoMatches => "no matches".to_owned(),
            SearchPalettePhase::NoMoreResults => "no remaining results".to_owned(),
            SearchPalettePhase::Results => {
                format!("{count} result{}", if count == 1 { "" } else { "s" })
            }
        };
        let message = match phase {
            SearchPalettePhase::Blank => Some("Type to search your saved items."),
            SearchPalettePhase::Searching => Some("Searching local titles and text…"),
            SearchPalettePhase::Error => Some("Search failed; edit the query or retry."),
            SearchPalettePhase::NoMatches => Some("No matches for this query."),
            SearchPalettePhase::NoMoreResults => {
                Some("No remaining results. Completed items leave the palette.")
            }
            SearchPalettePhase::Results => None,
        };
        let rows = if phase == SearchPalettePhase::Results {
            palette
                .rows
                .iter()
                .map(|row| {
                    let (meta_lead, meta_lane, meta_tail) = meta_parts(row);
                    PaletteRow {
                        id: row.item_id.to_string(),
                        title: row.title.clone(),
                        meta: format!("{meta_lead}{meta_lane}{meta_tail}"),
                        lane_colour: row
                            .section
                            .as_deref()
                            .and_then(|name| self.controller.lane_colour_of_name(name)),
                        meta_lead,
                        meta_lane,
                        meta_tail,
                        // The title fallback is plain text, never marked up.
                        snippet_runs: if row.snippet.is_empty() {
                            vec![SnippetRun {
                                text: row.title.clone(),
                                hit: false,
                            }]
                        } else {
                            snippet_runs(&row.snippet)
                        },
                        selected: Some(row.item_id) == palette.selected,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let has_rows = !rows.is_empty();
        let selected = palette.selected.filter(|_| has_rows);
        let error = palette
            .error
            .clone()
            .or_else(|| self.controller.error().map(str::to_owned));
        let notice = palette.notice.clone();
        let query = palette.query.clone();
        Some(PaletteView {
            query: self.text.value(FieldId::Search, &query),
            placeholder: "Search titles and text…".to_owned(),
            count_label,
            phase: phase.into(),
            rows,
            message: message.map(str::to_owned),
            error,
            notice,
            // Palette notices are warnings, except the one that reports a filing.
            notice_tone: if palette.notice.as_deref() == Some(FILED_REFRESHING) {
                Tone::Notice
            } else {
                Tone::Info
            },
            hints: SEARCH_PALETTE_HINTS
                .iter()
                .map(|(key, action)| Hint::new(key, action))
                .collect(),
            results_caps: "RESULTS".to_owned(),
            open_label: has_rows.then(|| "Open".to_owned()),
            done_label: has_rows.then(|| "Mark done".to_owned()),
            delete: selected.map(|id| self.delete_control(DeleteScope::Palette, id)),
            close_label: "Close".to_owned(),
            esc_label: "Esc".to_owned(),
        })
    }
}

/// The meta line in three parts so the front end can draw the lane's swatch before the lane:
/// `("Done · ", "Study", " · Article · 5 min")`. A captured item names the Inbox rather than
/// a lane, and an unknown estimate is left out instead of printed as a dash.
pub(super) fn meta_parts(row: &crate::SearchRow) -> (String, String, String) {
    let lead = match row.state {
        lestuds_core::ItemState::Done => "Done · ",
        lestuds_core::ItemState::Archived => "Archived · ",
        _ => "",
    };
    let place = row.section.clone().unwrap_or_else(|| {
        if row.state == lestuds_core::ItemState::Inbox {
            "Inbox".to_owned()
        } else {
            "—".to_owned()
        }
    });
    let medium = crate::medium_label(row.medium);
    let tail = row.est_minutes.map_or_else(
        || format!(" · {medium}"),
        |minutes| format!(" · {medium} · {}", super::duration_label(minutes)),
    );
    (lead.to_owned(), place, tail)
}

#[cfg(test)]
mod tests {
    use super::{snippet_runs, SnippetRun};
    use lestuds_store::{HIT_END, HIT_START};

    fn run(text: &str, hit: bool) -> SnippetRun {
        SnippetRun {
            text: text.to_owned(),
            hit,
        }
    }

    #[test]
    fn a_snippet_without_hits_is_one_plain_run() {
        assert_eq!(snippet_runs("plain text"), vec![run("plain text", false)]);
        assert_eq!(snippet_runs("").len(), 0);
    }

    #[test]
    fn hits_split_into_flagged_runs() {
        let snippet = format!("…repays {HIT_START}the{HIT_END} time {HIT_START}you{HIT_END}…");
        assert_eq!(
            snippet_runs(&snippet),
            vec![
                run("…repays ", false),
                run("the", true),
                run(" time ", false),
                run("you", true),
                run("…", false),
            ]
        );
    }

    #[test]
    fn literal_brackets_stay_text() {
        let snippet = format!("see [1] and {HIT_START}[x]{HIT_END}");
        assert_eq!(
            snippet_runs(&snippet),
            vec![run("see [1] and ", false), run("[x]", true)]
        );
    }

    #[test]
    fn an_unterminated_marker_marks_the_rest_as_a_hit() {
        let snippet = format!("a {HIT_START}cut off");
        assert_eq!(
            snippet_runs(&snippet),
            vec![run("a ", false), run("cut off", true)]
        );
        let stray = format!("a{HIT_END} b");
        assert_eq!(
            snippet_runs(&stray),
            vec![run("a", false), run(" b", false)]
        );
    }
}
