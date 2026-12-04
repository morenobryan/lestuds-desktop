//! The non-article detail screen.

use lestuds_core::Medium;
use serde::Serialize;

use super::{medium_caps, state_label};
use crate::app::command::{DetailFieldId, FieldId};
use crate::app::text::TextValue;
use crate::app::AppState;
use crate::controller::DetailField as ControllerField;

/// The header buttons that apply to this item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailActions {
    /// `Open externally` (the item has a URL).
    pub open_external: bool,
    /// `Mark watched/read` (video and paper).
    pub mark_consumed: bool,
}

/// The screen shown when the detail view is active but no item is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DetailEmpty {
    /// The heading.
    pub title: String,
    /// The explanation.
    pub message: String,
}

impl DetailEmpty {
    pub(super) fn new() -> Self {
        Self {
            title: "Detail".to_owned(),
            message: "No item is open. Esc returns to the bench.".to_owned(),
        }
    }
}

/// One label and value on the metadata rail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetadataLine {
    /// The label.
    pub label: String,
    /// The value.
    pub value: String,
}

/// The book card's progress, with its caption.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CardProgress {
    /// Bar fill, `0.0..=1.0`.
    pub fraction: f32,
    /// `"40% read · total 300 pages"`.
    pub label: String,
}

/// One editable field in the card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DetailField {
    /// The field's identity across the ABI.
    pub field: FieldId,
    /// The label above the box.
    pub label: String,
    /// The text and its revision.
    pub value: TextValue,
    /// Shown while the text is empty.
    pub placeholder: String,
    /// Whether the field owns keyboard input.
    pub active: bool,
}

/// The medium-specific editor card.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailCard {
    /// The card heading.
    pub title: String,
    /// The help line under it.
    pub help: Option<String>,
    /// The book's progress bar.
    pub progress: Option<CardProgress>,
    /// The editable fields.
    pub fields: Vec<DetailField>,
    /// The save button, only while a field is active.
    pub save_label: Option<String>,
}

/// Everything the detail screen draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailView {
    /// The back button, `"← Bench"`.
    pub back_label: String,
    /// The `Open externally` button.
    pub open_external_label: String,
    /// The `Mark watched/read` button.
    pub mark_consumed_label: String,
    /// The `Done` button.
    pub done_label: String,
    /// The title.
    pub title: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// `"VIDEO · LANE"`.
    pub caps_line: String,
    /// The byline.
    pub byline: Option<String>,
    /// Which header buttons show.
    pub actions: DetailActions,
    /// The rail, Kind through Progress.
    pub metadata: Vec<MetadataLine>,
    /// The cover card's caption.
    pub cover_caps: String,
    /// The editor card.
    pub card: Option<DetailCard>,
    /// A field-level error.
    pub error: Option<String>,
    /// The session notice.
    pub notice: Option<String>,
    /// The session error.
    pub global_error: Option<String>,
    /// The key legend.
    pub hint: String,
}

const HINT: &str = "o open externally · w watched/read · h hint (video/paper) · g pages (book, Tab switches page/total) · n notes (project) · x done · Esc bench";

fn line(label: &str, value: String) -> MetadataLine {
    MetadataLine {
        label: label.to_owned(),
        value,
    }
}

impl AppState {
    fn detail_field(
        &mut self,
        field: ControllerField,
        label: &str,
        placeholder: &str,
    ) -> DetailField {
        let id = FieldId::Detail {
            field: DetailFieldId::from(field),
        };
        let input = self
            .controller
            .detail()
            .map_or_else(String::new, |detail| detail.input(field).to_owned());
        DetailField {
            field: id,
            label: label.to_owned(),
            value: self.text.value(id, &input),
            placeholder: placeholder.to_owned(),
            active: self.controller.detail_active() == Some(field),
        }
    }

    pub(super) fn detail_view(&mut self) -> Option<DetailView> {
        let detail = self.controller.detail()?.clone();
        let item = &detail.item;
        let medium = crate::medium_label(item.medium);
        let section = detail.section_name.as_deref().unwrap_or("—");
        let estimate = item
            .est_minutes
            .map_or_else(|| "—".to_owned(), |minutes| format!("{minutes} min"));
        let save_visible = self.controller.detail_active().is_some();
        let save = |label: &str| save_visible.then(|| label.to_owned());
        let card = match item.medium {
            Medium::Video | Medium::Paper => Some(DetailCard {
                title: "Position".to_owned(),
                help: Some("Set a manual position hint (for example 12:30 or §3).".to_owned()),
                progress: None,
                fields: vec![self.detail_field(ControllerField::PositionHint, "Position", "—")],
                save_label: save("Save"),
            }),
            Medium::Book => {
                let total = item
                    .total_pages
                    .map_or_else(|| "—".to_owned(), |total| total.to_string());
                #[allow(clippy::cast_possible_truncation)] // A share in 0..=1.
                let fraction = item.progress as f32;
                Some(DetailCard {
                    title: "Book progress".to_owned(),
                    help: None,
                    progress: Some(CardProgress {
                        fraction,
                        label: format!("{:.0}% read · total {total} pages", item.progress * 100.0),
                    }),
                    fields: vec![
                        self.detail_field(ControllerField::Page, "Page", "Current page"),
                        self.detail_field(
                            ControllerField::TotalPages,
                            "Total pages",
                            "Total pages",
                        ),
                    ],
                    save_label: save("Save pages"),
                })
            }
            Medium::Project => Some(DetailCard {
                title: "Notes".to_owned(),
                help: Some("Plain text notes for this project.".to_owned()),
                progress: None,
                fields: vec![self.detail_field(ControllerField::Notes, "Notes", "—")],
                save_label: save("Save"),
            }),
            Medium::Article => None,
        };
        Some(DetailView {
            back_label: "← Bench".to_owned(),
            open_external_label: "Open externally".to_owned(),
            mark_consumed_label: "Mark watched/read".to_owned(),
            done_label: "Done".to_owned(),
            title: item.title.clone(),
            medium: item.medium,
            caps_line: format!("{} · {}", medium.to_uppercase(), section.to_uppercase()),
            byline: item.byline.clone(),
            actions: DetailActions {
                open_external: item.url.is_some(),
                mark_consumed: matches!(item.medium, Medium::Video | Medium::Paper),
            },
            metadata: vec![
                line("Kind", medium.to_owned()),
                line("Lane", section.to_owned()),
                line("Status", state_label(item.state).to_owned()),
                line("Estimate", estimate),
                line("Priority", format!("{:.2}", item.priority)),
                line("Progress", format!("{:.0}%", item.progress * 100.0)),
            ],
            cover_caps: medium_caps(item.medium),
            card,
            error: detail.error.clone(),
            notice: self.controller.notice().map(str::to_owned),
            global_error: self.controller.error().map(str::to_owned),
            hint: HINT.to_owned(),
        })
    }
}
