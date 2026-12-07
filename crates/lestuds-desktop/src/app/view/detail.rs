//! The non-article detail screen.

use lestuds_core::{Medium, SectionId};
use serde::Serialize;

use super::inbox::delete_action;
use super::{state_label, Hint};
use crate::app::command::{DetailFieldId, FieldId};
use crate::app::flow_delete::DeleteScope;
use crate::app::text::TextValue;
use crate::app::view_state::Tone;
use crate::app::AppState;
use crate::controller::medium_label;
use crate::controller::DetailField as ControllerField;

/// The header buttons that apply to this item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailActions {
    /// `Open externally` (the item has a URL).
    pub open_external: bool,
    /// `Mark watched` or `Mark read` (video and paper).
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
    /// A lane value's line colour index; absent on every other line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<u8>,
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
    /// The accessible name; the card's heading already names the field visually.
    pub label: String,
    /// The text and its revision.
    pub value: TextValue,
    /// Shown while the text is empty.
    pub placeholder: String,
    /// Whether the field owns keyboard input.
    pub active: bool,
    /// `"Press Enter to save"`, shown while the field is being edited.
    pub caption: Option<String>,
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
    /// The save button's full name, only while a field is active.
    pub save_label: Option<String>,
    /// `↵ save`, the save chip's key and words, present with the label.
    pub save_hint: Option<Hint>,
}

/// Everything the detail screen draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailView {
    /// The open item, which the Delete button names.
    pub id: String,
    /// The back button, `"← Bench"`.
    pub back_label: String,
    /// The `Open externally` button.
    pub open_external_label: String,
    /// The `Mark watched` or `Mark read` button.
    pub mark_consumed_label: String,
    /// The `Done` button.
    pub done_label: String,
    /// The title.
    pub title: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// `"Video · 20 min"`, the muted line under the title.
    pub meta_line: String,
    /// The byline.
    pub byline: Option<String>,
    /// Which header buttons show.
    pub actions: DetailActions,
    /// The rail, Lane through Progress.
    pub metadata: Vec<MetadataLine>,
    /// The editor card.
    pub card: Option<DetailCard>,
    /// A field-level error.
    pub error: Option<String>,
    /// The session notice.
    pub notice: Option<String>,
    /// How to colour [`DetailView::notice`].
    pub notice_tone: Tone,
    /// The session error.
    pub global_error: Option<String>,
    /// The key hints for this kind of item, in order.
    pub hints: Vec<Hint>,
    /// The header's Delete button and its confirmation.
    pub delete: super::DeleteControl,
    /// `o open externally`.
    pub open_external_hint: Hint,
    /// `w mark watched` or `w mark read`.
    pub mark_consumed_hint: Hint,
    /// `x mark done`.
    pub done_hint: Hint,
    /// `⌫ delete`, or `⌫ confirm delete` once armed.
    pub delete_hint: Hint,
    /// Whether the chips' keys work now: not while a field is being edited, when letters type.
    pub keys_live: bool,
}

/// The keys that work on this item, in the order the footer lists them.
///
/// While a field is being edited every letter types into it, so only the
/// editing keys apply: Enter saves, Esc cancels, and Tab moves between a
/// book's page and total.
fn hints_for(medium: Medium, has_url: bool, editing: bool) -> Vec<Hint> {
    if editing {
        let mut hints = vec![Hint::new("↵", "save"), Hint::new("Esc", "cancel")];
        if medium == Medium::Book {
            hints.push(Hint::new("Tab", "page or total"));
        }
        return hints;
    }
    let mut hints = Vec::new();
    if has_url {
        hints.push(Hint::new("o", "open externally"));
    }
    match medium {
        Medium::Video => hints.extend([
            Hint::new("w", "mark watched"),
            Hint::new("h", "edit position"),
        ]),
        Medium::Podcast => hints.extend([
            Hint::new("w", "mark listened"),
            Hint::new("h", "edit position"),
        ]),
        Medium::Paper => {
            hints.extend([Hint::new("w", "mark read"), Hint::new("h", "edit position")]);
        }
        Medium::Book => hints.push(Hint::new("g", "edit pages")),
        Medium::Project => hints.push(Hint::new("n", "edit notes")),
        Medium::Course => hints.extend([
            Hint::new("g", "edit progress"),
            Hint::new("n", "edit notes"),
        ]),
        Medium::Article => {}
    }
    hints.push(Hint::new("e", "edit estimate"));
    hints.extend([
        Hint::new("x", "mark done"),
        Hint::new("⌫", "delete"),
        Hint::new("Esc / ⌘←", "back"),
    ]);
    hints
}

fn line(label: &str, value: String) -> MetadataLine {
    MetadataLine {
        label: label.to_owned(),
        value,
        colour: None,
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
        let active = self.controller.detail_active() == Some(field);
        let input = self
            .controller
            .detail()
            .map_or_else(String::new, |detail| detail.input(field).to_owned());
        DetailField {
            field: id,
            label: label.to_owned(),
            value: self.text.value(id, &input),
            placeholder: placeholder.to_owned(),
            active,
            caption: active.then(|| "Press Enter to save".to_owned()),
        }
    }

    /// The rail's Lane line: the lane (or a dash) with its line colour.
    fn lane_line(&self, id: Option<SectionId>, name: Option<&str>) -> MetadataLine {
        MetadataLine {
            colour: id.and_then(|id| self.controller.lane_colour_of_id(id)),
            ..line("Lane", name.unwrap_or("—").to_owned())
        }
    }

    /// Every card ends with the Estimate field. While it is the active field the card's Save
    /// is a plain Save, not the card's own (`Save pages`).
    fn add_estimate_field(&mut self, card: &mut DetailCard) {
        if self.controller.detail_active() == Some(ControllerField::Estimate) {
            card.save_label = Some("Save".to_owned());
            card.save_hint = Some(Hint::new("↵", "save"));
        }
        card.fields.push(self.detail_field(
            ControllerField::Estimate,
            "Estimate",
            "Minutes, like 45 or 1h30",
        ));
    }

    /// A course's card: how far along it is, then its notes.
    fn course_card(&mut self, progress: f64, save_visible: bool) -> DetailCard {
        let mut card = self.notes_card(Medium::Course, save_visible);
        "Course progress".clone_into(&mut card.title);
        card.help = None;
        #[allow(clippy::cast_possible_truncation)] // A share in 0..=1.
        let fraction = progress as f32;
        card.progress = Some(CardProgress {
            fraction,
            label: format!("{:.0}% complete", progress * 100.0),
        });
        card.fields.insert(
            0,
            self.detail_field(ControllerField::Progress, "Progress (%)", "e.g. 40"),
        );
        card
    }

    /// The notes card shared by projects and courses.
    fn notes_card(&mut self, medium: Medium, save_visible: bool) -> DetailCard {
        DetailCard {
            title: format!("{} notes", medium_label(medium)),
            help: Some(format!(
                "Plain text notes for this {}.",
                medium_label(medium).to_lowercase()
            )),
            progress: None,
            fields: vec![self.detail_field(ControllerField::Notes, "Notes", "Add notes…")],
            save_label: save_visible.then(|| "Save".to_owned()),
            save_hint: save_visible.then(|| Hint::new("↵", "save")),
        }
    }

    pub(super) fn detail_view(&mut self) -> Option<DetailView> {
        let detail = self.controller.detail()?.clone();
        let item = &detail.item;
        let medium = crate::medium_label(item.medium);
        let estimate = item
            .est_minutes
            .map_or_else(|| "—".to_owned(), super::duration_label);
        let save_visible = self.controller.detail_active().is_some();
        let save = |label: &str| save_visible.then(|| label.to_owned());
        let save_hint = |action: &str| save_visible.then(|| Hint::new("↵", action));
        let mut card = match item.medium {
            Medium::Video | Medium::Paper | Medium::Podcast => Some(DetailCard {
                title: "Position".to_owned(),
                help: Some("Where you stopped, so you can pick up again.".to_owned()),
                progress: None,
                fields: vec![self.detail_field(
                    ControllerField::PositionHint,
                    "Stopped at",
                    "For example 12:30 or §3",
                )],
                save_label: save("Save"),
                save_hint: save_hint("save"),
            }),
            Medium::Book => {
                let read = format!("{:.0}% read", item.progress * 100.0);
                let label = item.total_pages.map_or_else(
                    || format!("{read} · page count not set"),
                    |total| format!("{read} · total {total} pages"),
                );
                #[allow(clippy::cast_possible_truncation)] // A share in 0..=1.
                let fraction = item.progress as f32;
                Some(DetailCard {
                    title: "Book progress".to_owned(),
                    help: None,
                    progress: Some(CardProgress { fraction, label }),
                    fields: vec![
                        self.detail_field(ControllerField::Page, "Page", "e.g. 42"),
                        self.detail_field(ControllerField::TotalPages, "Total pages", "e.g. 320"),
                    ],
                    save_label: save("Save pages"),
                    save_hint: save_hint("save pages"),
                })
            }
            Medium::Project => Some(self.notes_card(item.medium, save_visible)),
            Medium::Course => Some(self.course_card(item.progress, save_visible)),
            Medium::Article => None,
        };
        if let Some(card) = card.as_mut() {
            self.add_estimate_field(card);
        }
        let delete = self.delete_control(DeleteScope::Detail, item.id);
        let consumed = match item.medium {
            Medium::Video => "Mark watched",
            Medium::Podcast => "Mark listened",
            _ => "Mark read",
        };
        Some(DetailView {
            id: item.id.to_string(),
            back_label: super::back_label(self.controller.back_list()),
            open_external_label: "Open externally".to_owned(),
            mark_consumed_label: consumed.to_owned(),
            mark_consumed_hint: Hint::new("w", &consumed.to_lowercase()),
            open_external_hint: Hint::new("o", "open externally"),
            done_hint: Hint::new("x", "mark done"),
            delete_hint: Hint::new("⌫", &delete_action(&delete.label)),
            keys_live: !save_visible,
            done_label: "Mark done".to_owned(),
            title: item.title.clone(),
            medium: item.medium,
            meta_line: item.est_minutes.map_or_else(
                || medium.to_owned(),
                |minutes| format!("{medium} · {}", super::duration_label(minutes)),
            ),
            byline: item.byline.clone(),
            actions: DetailActions {
                open_external: item.url.is_some(),
                mark_consumed: matches!(
                    item.medium,
                    Medium::Video | Medium::Paper | Medium::Podcast
                ),
            },
            metadata: vec![
                self.lane_line(item.section_id, detail.section_name.as_deref()),
                line("Status", state_label(item.state).to_owned()),
                line("Estimate", estimate),
                line("Progress", format!("{:.0}%", item.progress * 100.0)),
            ],
            card,
            error: detail.error.clone(),
            notice: self.controller.notice().map(str::to_owned),
            notice_tone: self.notice_tone(),
            global_error: self.controller.error().map(str::to_owned),
            delete,
            hints: hints_for(
                item.medium,
                item.url.is_some(),
                self.controller.detail_active().is_some(),
            ),
        })
    }
}
