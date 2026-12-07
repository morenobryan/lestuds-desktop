//! The chrome fields of [`ViewState`]: title, nav, banners, capture strip, focus.

use lestuds_core::Medium;
use lestuds_store::config::Channel;

use crate::app::command::{BannerKind, FieldId};
use crate::app::view_state::{Banner, CaptureMediumOption, CaptureStrip, Nav, Tone, ViewState};
use crate::app::AppState;
use crate::controller::{medium_label, View};

impl AppState {
    /// The nav counts, banners, capture strip and focus around the active screen.
    pub(crate) fn chrome(&mut self) -> ViewState {
        let view = self.controller.view();
        let dismiss = || Some("Dismiss".to_owned());
        let banners = self
            .api_unavailable
            .iter()
            .map(|status| Banner {
                kind: BannerKind::Api,
                tone: Tone::Info,
                text: status.clone(),
                dismiss_label: None,
                action_label: None,
            })
            .chain(self.controller.error().map(|text| Banner {
                kind: BannerKind::Error,
                tone: Tone::Error,
                text: text.to_owned(),
                dismiss_label: dismiss(),
                action_label: None,
            }))
            .chain(self.controller.notice().map(|text| Banner {
                kind: BannerKind::Notice,
                tone: self.notice_tone(),
                text: text.to_owned(),
                dismiss_label: dismiss(),
                action_label: self.notice_action_label(),
            }))
            .collect();
        let capture = matches!(view, View::Bench | View::Inbox).then(|| CaptureStrip {
            url: self.text.value(FieldId::Url, self.controller.url_input()),
            editing: self.controller.url_editing(),
            extracting: self.controller.extraction_running(),
            placeholder: "Add a URL".to_owned(),
            add_label: "Add".to_owned(),
            extract_label: "Extract".to_owned(),
            refresh_label: "Refresh".to_owned(),
            extract_help: "Fetch the article text for captured links".to_owned(),
            refresh_help: "Refresh the bench and your calendar".to_owned(),
            extracting_label: "extracting…".to_owned(),
            medium: self.controller.capture_medium(),
            mediums: [
                Medium::Article,
                Medium::Paper,
                Medium::Video,
                Medium::Book,
                Medium::Project,
            ]
            .into_iter()
            .map(|medium| CaptureMediumOption {
                medium,
                label: medium_label(medium).to_owned(),
            })
            .collect(),
            medium_help: "What you are adding: books, videos and projects are not fetched"
                .to_owned(),
        });
        ViewState {
            view,
            window_title: Channel::current().display_name().to_owned(),
            nav: Nav {
                inbox_count: Some(self.controller.inbox().len()).filter(|count| *count > 0),
                review_count: Some(self.controller.review_total_pending_count())
                    .filter(|count| *count > 0),
                bench_label: "Bench".to_owned(),
                inbox_label: "Inbox".to_owned(),
                review_label: "Review".to_owned(),
                search_label: "Search everything".to_owned(),
                settings_label: "Settings".to_owned(),
                shortcuts_label: "? All shortcuts".to_owned(),
            },
            banners,
            capture,
            bench: None,
            inbox: None,
            reader: None,
            reader_empty: None,
            detail: None,
            detail_empty: None,
            review: None,
            settings: None,
            palette: None,
            pairing: None,
            shortcuts: None,
            focus: self.focus(),
        }
    }

    /// The colour of the controller's notice: neutral for a confirmation,
    /// amber for everything that warns.
    pub(crate) fn notice_tone(&self) -> Tone {
        if self.controller.notice_is_confirmation() {
            Tone::Notice
        } else {
            Tone::Info
        }
    }

    /// Which native field should hold focus.
    pub(crate) fn focus(&self) -> Option<FieldId> {
        if self.controller.search_palette_open() {
            return Some(FieldId::Search);
        }
        if self.controller.view() == View::Inbox && self.controller.new_lane_editing() {
            return Some(FieldId::NewLane);
        }
        if self.controller.view() == View::Settings {
            if self.settings_ui.port_editing {
                return Some(FieldId::Port);
            }
            if let Some(field) = self.settings_ui.section_commands.active() {
                return Some(FieldId::Command {
                    section: field.section,
                    kind: field.kind.into(),
                });
            }
            if let Some((section, _)) = self.lanes_ui.rename {
                return Some(FieldId::LaneName { section });
            }
            if self.lanes_ui.new_lane_editing {
                return Some(FieldId::NewLaneSetting);
            }
        }
        if let Some(field) = self.controller.detail_active() {
            return Some(FieldId::Detail {
                field: field.into(),
            });
        }
        self.controller.url_editing().then_some(FieldId::Url)
    }
}
