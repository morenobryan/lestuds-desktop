//! The Settings screen.

use lestuds_store::RunKind;
use serde::Serialize;

use super::reader::{font_segments, width_segments};
use super::Segment;
use crate::app::command::{CommandKind, FieldId};
use crate::app::text::TextValue;
use crate::app::view_state::Tone;
use crate::app::AppState;
use crate::settings::{
    command_kind_label, offline_settings_warning, port_note, remove_origin_help,
    rotate_confirmation, CommandField, PortNote,
};

/// The API connection line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConnectionView {
    /// `Running on 127.0.0.1:8765` or `Unavailable`.
    pub status: String,
    /// Whether the API is serving (success colour) or not (danger colour).
    pub running: bool,
}

/// The port field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortView {
    /// The field text: the edit buffer while editing, else the configured port.
    pub value: TextValue,
    /// Whether the field is being edited.
    pub editing: bool,
    /// What the configured port means for the running server.
    pub note: String,
    /// Whether the note is a problem (the API is not serving), so it takes the danger colour.
    pub note_is_problem: bool,
}

/// The rotate-token control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RotateView {
    /// Whether the confirmation is showing.
    pub confirming: bool,
    /// The confirmation text.
    pub confirmation: String,
}

/// One paired browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OriginRow {
    /// The origin shown.
    pub origin: String,
    /// What `RemoveOrigin` sends.
    pub target: String,
}

/// The auto-file row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoFileView {
    /// Whether auto-file is on.
    pub on: bool,
    /// `On` or `Off`.
    pub label: String,
    /// `Turn off` or `Turn on`.
    pub button_label: String,
}

/// The calendar row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarView {
    /// The status word.
    pub status: String,
    /// Whether calendar awareness is on.
    pub enabled: bool,
    /// `Turn off` or `Turn on`.
    pub button_label: String,
}

/// The reader typography controls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderSettingsView {
    /// Small / Medium / Large.
    pub font_options: Vec<Segment>,
    /// Narrow / Medium / Wide.
    pub width_options: Vec<Segment>,
}

/// One colour in a lane's colour menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LaneColourOption {
    /// What `setLaneColour` sends.
    pub index: u8,
    /// `Teal`, `Cobalt`, and so on.
    pub name: String,
}

/// One lane in the Lanes card.
// Independent wire flags the front end reads one by one.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneRow {
    /// The lane; what the lane commands send.
    pub id: String,
    /// The lane's name.
    pub name: String,
    /// The lane's line colour index as drawn: the chosen one, else its position's.
    pub colour: u8,
    /// The name of the drawn colour.
    pub colour_name: String,
    /// The chosen colour index; `None` while the lane is on Automatic.
    pub chosen_colour: Option<u8>,
    /// Live (queued or reading) items in the lane.
    pub count: usize,
    /// `1 item`, `12 items`.
    pub count_label: String,
    /// Whether it is the focus lane.
    pub focused: bool,
    /// `Clear focus` or `Focus`.
    pub focus_label: String,
    /// Whether the up arrow can move it.
    pub can_move_up: bool,
    /// Whether the down arrow can move it.
    pub can_move_down: bool,
    /// `Remove…` or `Confirm remove`.
    pub remove_label: String,
    /// Whether the next remove request removes the lane.
    pub remove_armed: bool,
    /// What removing the lane does; shown while the removal is armed.
    pub remove_confirm_line: Option<String>,
    /// The name field's text while the lane is being renamed.
    pub editing: Option<TextValue>,
}

/// The Lanes card: the rows and the field that adds one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanesView {
    /// One row per lane, in lane order.
    pub rows: Vec<LaneRow>,
    /// The eight colours a lane can take, in index order.
    pub colours: Vec<LaneColourOption>,
    /// The menu entry that returns a lane to its position colour.
    pub automatic_label: String,
    /// The tooltip and screen-reader name of the swatch menu.
    pub colour_help: String,
    /// The "New lane…" field.
    pub new_lane: TextValue,
    /// Whether the "New lane…" field owns keyboard input.
    pub new_lane_editing: bool,
    /// Shown while the field is empty.
    pub new_lane_placeholder: String,
    /// The add button.
    pub add_label: String,
    /// The up arrow's tooltip.
    pub move_up_help: String,
    /// The down arrow's tooltip.
    pub move_down_help: String,
    /// The tooltip that explains clicking a name.
    pub rename_help: String,
}

/// The Backup card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupView {
    /// The newest backup's label.
    pub last: String,
    /// `the 7 most recent`.
    pub retention: String,
    /// A retention prune warning.
    pub warning: Option<String>,
    /// The newest failure.
    pub error: Option<String>,
    /// Whether a backup is running.
    pub running: bool,
    /// `Back up now` or `Backing up…`.
    pub button_label: String,
}

/// One refresh or audit command editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandEditor {
    /// The field's identity across the ABI.
    pub field: FieldId,
    /// `Refresh` or `Audit`.
    pub label: String,
    /// The text and its revision.
    pub value: TextValue,
    /// Shown while the text is empty.
    pub placeholder: String,
    /// Whether the field owns keyboard input.
    pub active: bool,
    /// Whether the text differs from what is saved.
    pub dirty: bool,
    /// Whether the stored argv cannot be shown losslessly.
    pub lossy: bool,
}

/// One lane's command editors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRowView {
    /// The lane.
    pub section: String,
    /// The lane's name.
    pub name: String,
    /// The refresh command.
    pub refresh: CommandEditor,
    /// The audit command.
    pub audit: CommandEditor,
    /// The row's error.
    pub error: Option<String>,
    /// The row's notice.
    pub notice: Option<String>,
}

/// Every fixed string the Settings screen draws, verbatim from the GPUI view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsLabels {
    /// `Settings`
    pub title: String,
    /// `Connection and capture · Esc returns to `
    pub subtitle: String,
    /// `Connection`
    pub connection: String,
    /// `API`
    pub api: String,
    /// `Port`
    pub port: String,
    /// `Loopback only (127.0.0.1).`
    pub loopback: String,
    /// `Browser token`
    pub browser_token: String,
    /// `Token`
    pub token: String,
    /// `Copy only for a trusted paired extension`
    pub token_help: String,
    /// `Paired browsers`
    pub paired_browsers: String,
    /// `No browser extensions are paired.`
    pub no_origins: String,
    /// `Capture`
    pub capture: String,
    /// `Auto-file captures`
    pub auto_file: String,
    /// `Last used lane`
    pub default_section: String,
    /// `Auto-file sends captures to the last use`
    pub capture_help: String,
    /// `Calendar`
    pub calendar: String,
    /// `Use calendar free/busy to suggest the mo`
    pub calendar_label: String,
    /// `Reads only when you are busy, on this Ma`
    pub calendar_help: String,
    /// `Reader`
    pub reader: String,
    /// `Typography applies immediately and is ke`
    pub reader_help: String,
    /// `Text size`
    pub text_size: String,
    /// `Line width`
    pub line_width: String,
    /// `Lanes`
    pub lanes: String,
    /// What the Lanes card is for.
    pub lanes_help: String,
    /// `No lanes yet.`
    pub no_sections: String,
    /// `★ focus`
    pub focus_tag: String,
    /// `Backup`
    pub backup: String,
    /// `Last backup`
    pub last_backup: String,
    /// `Keeps`
    pub retention: String,
    /// `A verified copy is written to the data f`
    pub backup_help: String,
    /// `Lane commands`
    pub section_commands: String,
    /// The one plain sentence under `Lane commands`.
    pub commands_summary: String,
    /// `How commands run`, the label of the technical disclosure.
    pub commands_how: String,
    /// `Advanced`, the heading over the connection and command panels.
    pub advanced: String,
    /// `unsaved`
    pub unsaved: String,
    /// `Stored argv contains whitespace or an em`
    pub lossy_warning: String,
    /// `Save`
    pub save: String,
    /// `Cancel`
    pub cancel: String,
    /// `Edit`
    pub edit: String,
    /// `Copy`
    pub copy: String,
    /// `Rotate token…`
    pub rotate: String,
    /// `Rotate token`
    pub confirm_rotate: String,
    /// `Remove`
    pub remove: String,
    /// `Clear`
    pub clear: String,
}

impl SettingsLabels {
    pub(super) fn new() -> Self {
        Self {
            title: "Settings".to_owned(),
            subtitle: "Reading, capture and backup preferences".to_owned(),
            connection: "Connection".to_owned(),
            api: "API".to_owned(),
            port: "Port".to_owned(),
            loopback: "Only this Mac can connect.".to_owned(),
            browser_token: "Browser token".to_owned(),
            token: "Token".to_owned(),
            token_help: "Copy this only into a browser extension or command-line tool you trust. The full token is never shown here.".to_owned(),
            paired_browsers: "Paired browsers".to_owned(),
            no_origins: "No browser extensions are paired.".to_owned(),
            capture: "Capture".to_owned(),
            auto_file: "Auto-file captures".to_owned(),
            default_section: "Last used lane".to_owned(),
            capture_help: "Auto-file sends captures to the last used lane; with it off they land in the Inbox.".to_owned(),
            calendar: "Calendar".to_owned(),
            calendar_label: "Use calendar free/busy to suggest the moment".to_owned(),
            calendar_help: "Reads only when you are busy, on this Mac. Event titles and details are never read or stored.".to_owned(),
            reader: "Reader".to_owned(),
            reader_help: "Typography applies immediately and is kept across items and restarts.".to_owned(),
            text_size: "Text size".to_owned(),
            line_width: "Line width".to_owned(),
            lanes: "Lanes".to_owned(),
            lanes_help: "Add, rename, colour and reorder your lanes. One lane can be the focus.".to_owned(),
            no_sections: "No lanes yet.".to_owned(),
            focus_tag: "★ focus".to_owned(),
            backup: "Backup".to_owned(),
            last_backup: "Last backup".to_owned(),
            retention: "Keeps".to_owned(),
            backup_help: "Lestuds backs up your library once a day to its data folder.".to_owned(),
            section_commands: "Lane commands".to_owned(),
            commands_summary: "Commands that look for new items or check for outdated ones in each lane.".to_owned(),
            commands_how: "How commands run".to_owned(),
            advanced: "Advanced".to_owned(),
            unsaved: "unsaved".to_owned(),
            lossy_warning: "This command has spaces or an empty part that cannot be shown exactly. Saving without editing keeps it as is; editing replaces it.".to_owned(),
            save: "Save".to_owned(),
            cancel: "Cancel".to_owned(),
            edit: "Edit".to_owned(),
            copy: "Copy".to_owned(),
            rotate: "Rotate token…".to_owned(),
            confirm_rotate: "Rotate token".to_owned(),
            remove: "Remove".to_owned(),
            clear: "Clear".to_owned(),
        }
    }
}

/// Settings once the snapshot has loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsBody {
    /// The fixed copy.
    pub labels: SettingsLabels,
    /// The offline warning.
    pub warning: Option<String>,
    /// The API connection.
    pub connection: ConnectionView,
    /// The port field.
    pub port: PortView,
    /// The last characters of the token.
    pub token_tail: String,
    /// `•••• abcd`.
    pub token_display: String,
    /// The rotate control.
    pub rotate: RotateView,
    /// The paired-browser help line.
    pub origins_help: String,
    /// The paired browsers.
    pub origins: Vec<OriginRow>,
    /// The auto-file row.
    pub auto_file: AutoFileView,
    /// The remembered default lane.
    pub default_section: String,
    /// The remembered lane's line colour index; `None` when none is remembered.
    pub default_section_colour: Option<u8>,
    /// The calendar row.
    pub calendar: CalendarView,
    /// The reader typography controls.
    pub reader: ReaderSettingsView,
    /// The Lanes card.
    pub lanes: LanesView,
    /// The Backup card.
    pub backup: BackupView,
    /// The technical detail behind `How commands run`.
    pub commands_help: Vec<String>,
    /// The command editors, one row per lane.
    pub command_rows: Vec<CommandRowView>,
    /// The newest error.
    pub error: Option<String>,
    /// The newest notice.
    pub notice: Option<String>,
    /// How to colour [`SettingsView::notice`]; settings notices report successes.
    pub notice_tone: Tone,
}

/// Everything the Settings screen draws.
///
/// While the snapshot loads only `loading` is present; afterwards the body's fields
/// sit beside it at the top level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingsView {
    /// The loading or load-failure message.
    pub loading: Option<String>,
    /// The loaded body.
    #[serde(flatten)]
    pub body: Option<SettingsBody>,
}

const COMMANDS_HELP: [&str; 4] = [
    "Commands run directly as argv, with no shell. Each field splits on whitespace only: quotes are literal and there is no quoting or escaping.",
    "A bare executable name is resolved through PATH; absolute paths are allowed, and a relative path containing a separator is rejected. Saving an empty field clears that command.",
    "Each run receives LESTUDS_API_URL, LESTUDS_TOKEN, LESTUDS_RUN_ID, LESTUDS_SECTION and LESTUDS_SECTION_KIND.",
    "Lane commands share config.json with pairing and serve settings; lestuds assumes one process writes it. A separately running `lestuds serve` keeps its old snapshot until it restarts.",
];

const fn on_off_button(on: bool) -> &'static str {
    if on {
        "Turn off"
    } else {
        "Turn on"
    }
}

impl AppState {
    fn command_editor(&mut self, index: usize, kind: RunKind) -> Option<CommandEditor> {
        let row = self.settings_ui.section_commands.rows().get(index)?;
        let field = FieldId::Command {
            section: row.section,
            kind: CommandKind::from(kind),
        };
        let input = row.input(kind).to_owned();
        let dirty = row.is_dirty(kind);
        let lossy = row.is_lossy(kind);
        let active = self.settings_ui.section_commands.active()
            == Some(CommandField {
                section: row.section,
                kind,
            });
        Some(CommandEditor {
            field,
            label: command_kind_label(kind).to_owned(),
            value: self.text.value(field, &input),
            placeholder: "No command".to_owned(),
            active,
            dirty,
            lossy,
        })
    }

    /// The Lanes card, with the arm and edit state of this session.
    fn lanes_view(&mut self) -> LanesView {
        let sections = self.controller.sections().to_vec();
        let last = sections.len().saturating_sub(1);
        let rows = sections
            .iter()
            .enumerate()
            .map(|(position, section)| {
                let colour = crate::theme::lane_colour(section, position);
                let armed = self
                    .lanes_ui
                    .remove_arm
                    .is_some_and(|(id, _)| id == section.id);
                let count = self.controller.lane_item_count(section.id);
                let editing = self
                    .lanes_ui
                    .rename
                    .as_ref()
                    .filter(|(id, _)| *id == section.id)
                    .map(|(_, name)| name.clone())
                    .map(|name| {
                        self.text.value(
                            FieldId::LaneName {
                                section: section.id,
                            },
                            &name,
                        )
                    });
                LaneRow {
                    id: section.id.to_string(),
                    name: section.name.clone(),
                    colour,
                    colour_name: colour_name(colour).to_owned(),
                    chosen_colour: section.colour,
                    count,
                    count_label: if count == 1 {
                        "1 item".to_owned()
                    } else {
                        format!("{count} items")
                    },
                    focused: section.is_focus,
                    focus_label: if section.is_focus {
                        "Clear focus"
                    } else {
                        "Focus"
                    }
                    .to_owned(),
                    can_move_up: position > 0,
                    can_move_down: position < last,
                    remove_label: crate::app::flow_lanes::remove_label(armed).to_owned(),
                    remove_armed: armed,
                    remove_confirm_line: armed.then(|| remove_confirm_line(count)),
                    editing,
                }
            })
            .collect();
        let new_lane = self
            .text
            .value(FieldId::NewLaneSetting, &self.lanes_ui.new_lane.clone());
        LanesView {
            rows,
            colours: crate::app::flow_lanes::LANE_COLOUR_NAMES
                .iter()
                .enumerate()
                .map(|(index, name)| LaneColourOption {
                    index: u8::try_from(index).unwrap_or(0),
                    name: (*name).to_owned(),
                })
                .collect(),
            automatic_label: "Automatic".to_owned(),
            colour_help: "Lane colour".to_owned(),
            new_lane,
            new_lane_editing: self.lanes_ui.new_lane_editing,
            new_lane_placeholder: "New lane…".to_owned(),
            add_label: "Add".to_owned(),
            move_up_help: "Move up".to_owned(),
            move_down_help: "Move down".to_owned(),
            rename_help: "Click the name to rename".to_owned(),
        }
    }

    // One declarative pass over every card, as the GPUI view was.
    #[allow(clippy::too_many_lines)]
    pub(super) fn settings_view(&mut self) -> SettingsView {
        let Some(state) = self.settings_ui.state.clone() else {
            return SettingsView {
                loading: Some(
                    self.settings_ui
                        .error
                        .clone()
                        .unwrap_or_else(|| "Loading settings…".to_owned()),
                ),
                body: None,
            };
        };
        let bound_port = self.hosted.addr().map(|addr| addr.port());
        let serving = bound_port.is_some();
        let note = match port_note(state.port, bound_port) {
            PortNote::RunningSame => "",
            PortNote::RestartRequired => {
                "Restart lestuds to apply the configured port; make sure it is free."
            }
            PortNote::Unavailable => {
                "The API is not serving. Fix the configured port, then restart lestuds."
            }
        };
        let port_text = if self.settings_ui.port_editing {
            self.settings_ui.port_input.clone()
        } else {
            state.port.to_string()
        };
        let default_section = state.default_section.map_or_else(
            || "Inbox (no lane remembered)".to_owned(),
            |id| {
                self.controller
                    .sections()
                    .iter()
                    .find(|section| section.id == id)
                    .map_or_else(
                        || "Unknown lane (archived?)".to_owned(),
                        |section| section.name.clone(),
                    )
            },
        );
        let origins = state
            .paired_origins
            .iter()
            .filter_map(|origin| {
                self.settings_ui
                    .remove_origin_target(origin)
                    .map(|target| OriginRow {
                        origin: origin.clone(),
                        target,
                    })
            })
            .collect();
        let calendar_enabled = self.controller.calendar_enabled();
        let lanes = self.lanes_view();
        let backup = BackupView {
            last: self.backup_ui.last_backup_label(self.backup_clock.now()),
            retention: if self.backup_ui.retention == 1 {
                "the most recent".to_owned()
            } else {
                format!("the {} most recent", self.backup_ui.retention)
            },
            warning: self.backup_ui.warning.clone(),
            error: self.backup_ui.error.clone(),
            running: self.backup_ui.running,
            button_label: if self.backup_ui.running {
                "Backing up…"
            } else {
                "Back up now"
            }
            .to_owned(),
        };
        let mut command_rows = Vec::new();
        for index in 0..self.settings_ui.section_commands.rows().len() {
            let (Some(refresh), Some(audit)) = (
                self.command_editor(index, RunKind::Refresh),
                self.command_editor(index, RunKind::Audit),
            ) else {
                continue;
            };
            let Some(row) = self.settings_ui.section_commands.rows().get(index) else {
                continue;
            };
            command_rows.push(CommandRowView {
                section: row.section.to_string(),
                name: row.name.clone(),
                refresh,
                audit,
                error: row.error.clone(),
                notice: row.notice.clone(),
            });
        }
        let port_value = self.text.value(FieldId::Port, &port_text);
        SettingsView {
            loading: None,
            body: Some(SettingsBody {
                labels: SettingsLabels::new(),
                warning: offline_settings_warning(serving).map(str::to_owned),
                connection: ConnectionView {
                    status: bound_port.map_or_else(
                        || "Unavailable".to_owned(),
                        |port| format!("Running on 127.0.0.1:{port}"),
                    ),
                    running: serving,
                },
                port: PortView {
                    value: port_value,
                    editing: self.settings_ui.port_editing,
                    note: note.to_owned(),
                    note_is_problem: !serving,
                },
                token_display: format!("•••• {}", state.token_tail),
                token_tail: state.token_tail.clone(),
                rotate: RotateView {
                    confirming: self.settings_ui.confirm_rotate,
                    confirmation: rotate_confirmation(serving).to_owned(),
                },
                origins_help: remove_origin_help(serving).to_owned(),
                origins,
                auto_file: AutoFileView {
                    on: state.auto_file,
                    label: if state.auto_file { "On" } else { "Off" }.to_owned(),
                    button_label: on_off_button(state.auto_file).to_owned(),
                },
                default_section,
                default_section_colour: state
                    .default_section
                    .and_then(|id| self.controller.lane_colour_of_id(id)),
                calendar: CalendarView {
                    status: self.controller.calendar_status(),
                    enabled: calendar_enabled,
                    button_label: on_off_button(calendar_enabled).to_owned(),
                },
                reader: ReaderSettingsView {
                    font_options: font_segments(self.controller.reader_font_size(), true),
                    width_options: width_segments(self.controller.reader_line_width(), false),
                },
                lanes,
                backup,
                commands_help: COMMANDS_HELP
                    .iter()
                    .map(|line| (*line).to_owned())
                    .collect(),
                command_rows,
                error: self.settings_ui.error.clone(),
                notice: self.settings_ui.notice.clone(),
                notice_tone: if self
                    .settings_ui
                    .notice
                    .as_deref()
                    .is_some_and(crate::settings::notice_needs_action)
                {
                    Tone::Info
                } else {
                    Tone::Notice
                },
            }),
        }
    }
}

/// The name of line colour `index`.
fn colour_name(index: u8) -> &'static str {
    crate::app::flow_lanes::LANE_COLOUR_NAMES
        .get(usize::from(index))
        .copied()
        .unwrap_or("Automatic")
}

/// What removing a lane with `count` live items does.
fn remove_confirm_line(count: usize) -> String {
    match count {
        0 => "Removes the lane. Finished items keep their history.".to_owned(),
        1 => "Removes the lane. Its 1 item goes back to the Inbox; finished items keep their history.".to_owned(),
        n => format!("Removes the lane. Its {n} items go back to the Inbox; finished items keep their history."),
    }
}
