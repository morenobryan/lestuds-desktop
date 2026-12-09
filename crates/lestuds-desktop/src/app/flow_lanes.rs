//! Lane settings: add, rename, colour, reorder and remove lanes from Settings.
//!
//! Rust owns the validation and the words. The front end only draws the rows and
//! sends commands; each write is one store transaction on a worker, and its
//! snapshot replaces the displayed lanes under the usual action ticket.

use lestuds_core::SectionId;
use lestuds_store::StoreError;
use time::{Duration, OffsetDateTime};

use super::command::{Command, FieldId};
use super::{AppState, Done, Job, JobLabel, Output};
use crate::background::{self, LaneOutcome, LaneWrite};
use crate::service::{DesktopError, DesktopService};
use crate::settings::SectionCommandsState;

/// The Remove button before it is armed.
const REMOVE_LABEL: &str = "Remove…";
/// The Remove button once armed.
const CONFIRM_REMOVE_LABEL: &str = "Confirm remove";
/// A confirmation must have been armed this long before it is accepted, so a fast
/// double-click cannot arm and remove in one gesture.
const CONFIRM_DELAY: Duration = Duration::milliseconds(300);

/// The names of the eight lane colours, in colour index order.
pub const LANE_COLOUR_NAMES: [&str; 8] = [
    "Teal", "Cobalt", "Plum", "Brick", "Olive", "Steel", "Rose", "Indigo",
];

/// The Settings lane editor's own state.
#[derive(Debug, Default)]
pub struct LanesUi {
    /// The text of the "New lane…" field.
    pub new_lane: String,
    /// Whether the "New lane…" field owns keyboard input.
    pub new_lane_editing: bool,
    /// The lane being renamed and the name typed so far.
    pub rename: Option<(SectionId, String)>,
    /// The lane whose removal waits for its second request.
    pub remove_arm: Option<(SectionId, OffsetDateTime)>,
}

impl LanesUi {
    /// Whether a lane field owns keyboard input.
    #[must_use]
    pub const fn editing(&self) -> bool {
        self.new_lane_editing || self.rename.is_some()
    }

    /// Leave every lane field, keeping the text typed in the new-lane field.
    pub fn end_edits(&mut self) {
        self.new_lane_editing = false;
        self.rename = None;
    }
}

/// The button label for a lane's Remove control.
#[must_use]
pub const fn remove_label(armed: bool) -> &'static str {
    if armed {
        CONFIRM_REMOVE_LABEL
    } else {
        REMOVE_LABEL
    }
}

/// Whether `command` belongs to the lane editor.
pub(super) const fn is_lane_command(command: &Command) -> bool {
    match command {
        Command::CreateLane { .. }
        | Command::RenameLane { .. }
        | Command::SetLaneColour { .. }
        | Command::MoveLane { .. }
        | Command::RemoveLane { .. } => true,
        Command::BeginEdit { field }
        | Command::SetText { field, .. }
        | Command::Submit { field }
        | Command::CancelEdit { field } => {
            matches!(field, FieldId::NewLaneSetting | FieldId::LaneName { .. })
        }
        _ => false,
    }
}

fn already_exists(name: &str) -> String {
    format!("A lane called {name} already exists.")
}

/// Turn a store failure from a lane edit into the sentence Settings shows.
fn lane_error(error: &DesktopError, name: &str) -> String {
    match error {
        DesktopError::Store(StoreError::DuplicateSection) => already_exists(name),
        DesktopError::Store(StoreError::InvalidSectionName) => "Give the lane a name.".to_owned(),
        DesktopError::Store(StoreError::InvalidSection) => "That lane no longer exists.".to_owned(),
        other => other.to_string(),
    }
}

impl AppState {
    /// Route the lane editor's commands.
    pub(super) fn lane_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::BeginEdit { field } => self.begin_lane_edit(field),
            Command::SetText { field, text } => self.set_lane_text(field, &text),
            Command::Submit {
                field: FieldId::NewLaneSetting,
            } => {
                let name = self.lanes_ui.new_lane.clone();
                self.create_lane(&name, now)
            }
            Command::Submit {
                field: FieldId::LaneName { section },
            } => {
                let Some((_, name)) = self
                    .lanes_ui
                    .rename
                    .clone()
                    .filter(|(id, _)| *id == section)
                else {
                    return Output::default();
                };
                self.rename_lane(section, &name, now)
            }
            Command::CancelEdit {
                field: FieldId::NewLaneSetting,
            } => {
                self.lanes_ui.new_lane.clear();
                self.lanes_ui.new_lane_editing = false;
                Output::changed()
            }
            Command::CancelEdit {
                field: FieldId::LaneName { .. },
            } => {
                self.lanes_ui.rename = None;
                Output::changed()
            }
            Command::CreateLane { name } => self.create_lane(&name, now),
            Command::RenameLane { section, name } => self.rename_lane(section, &name, now),
            Command::SetLaneColour { section, colour } => {
                self.lane_job(LaneWrite::Colour(section, colour), String::new(), now)
            }
            Command::MoveLane { section, direction } => self.lane_job(
                LaneWrite::Move(section, direction.into()),
                String::new(),
                now,
            ),
            Command::RemoveLane { section } => self.remove_lane(section, now),
            _ => Output::default(),
        }
    }

    fn begin_lane_edit(&mut self, field: FieldId) -> Output {
        // One field owns the keyboard at a time.
        self.settings_ui.cancel_edits();
        self.lanes_ui.end_edits();
        match field {
            FieldId::NewLaneSetting => self.lanes_ui.new_lane_editing = true,
            FieldId::LaneName { section } => {
                let Some(name) = self
                    .controller
                    .sections()
                    .iter()
                    .find(|lane| lane.id == section)
                    .map(|lane| lane.name.clone())
                else {
                    return Output::default();
                };
                self.lanes_ui.rename = Some((section, name));
            }
            _ => return Output::default(),
        }
        Output::changed()
    }

    fn set_lane_text(&mut self, field: FieldId, text: &str) -> Output {
        match field {
            FieldId::NewLaneSetting => {
                self.text.record_sent(field, text);
                text.clone_into(&mut self.lanes_ui.new_lane);
            }
            FieldId::LaneName { section } => {
                let Some((_, name)) = self
                    .lanes_ui
                    .rename
                    .as_mut()
                    .filter(|(id, _)| *id == section)
                else {
                    return Output::default();
                };
                self.text.record_sent(field, text);
                text.clone_into(name);
            }
            _ => return Output::default(),
        }
        Output::changed()
    }

    /// Whether a live lane other than `except` already has `name` (ignoring case).
    fn lane_name_taken(&self, name: &str, except: Option<SectionId>) -> bool {
        let wanted = name.trim().to_lowercase();
        self.controller
            .sections()
            .iter()
            .any(|lane| Some(lane.id) != except && lane.name.trim().to_lowercase() == wanted)
    }

    fn create_lane(&mut self, name: &str, now: OffsetDateTime) -> Output {
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Output::changed();
        }
        if self.lane_name_taken(&name, None) {
            self.settings_ui.apply_failure(already_exists(&name));
            return Output::changed();
        }
        self.lane_job(LaneWrite::Create(name.clone()), name, now)
    }

    fn rename_lane(&mut self, section: SectionId, name: &str, now: OffsetDateTime) -> Output {
        let name = name.trim().to_owned();
        let Some(current) = self
            .controller
            .sections()
            .iter()
            .find(|lane| lane.id == section)
            .map(|lane| lane.name.clone())
        else {
            return Output::default();
        };
        // A blank name or an unchanged one just ends the edit.
        if name.is_empty() || name == current {
            self.lanes_ui.rename = None;
            return Output::changed();
        }
        if self.lane_name_taken(&name, Some(section)) {
            self.settings_ui.apply_failure(already_exists(&name));
            return Output::changed();
        }
        self.lane_job(LaneWrite::Rename(section, name.clone()), name, now)
    }

    /// `RemoveLane`: the first request arms, a second for the same lane removes it.
    fn remove_lane(&mut self, section: SectionId, now: OffsetDateTime) -> Output {
        let Some(name) = self
            .controller
            .sections()
            .iter()
            .find(|lane| lane.id == section)
            .map(|lane| lane.name.clone())
        else {
            return Output::default();
        };
        match self.lanes_ui.remove_arm {
            Some((armed, at)) if armed == section => {
                let elapsed = now - at;
                if elapsed.is_negative() {
                    // The clock stepped back: re-arm from now.
                    self.lanes_ui.remove_arm = Some((section, now));
                    return Output::default();
                }
                if elapsed < CONFIRM_DELAY {
                    return Output::default();
                }
                self.lanes_ui.remove_arm = None;
                // A bench filtered to the lane would otherwise stay on a lane that
                // no longer exists.
                if self.controller.moment().section == Some(section) {
                    self.controller.set_section(None);
                }
                self.lane_job(LaneWrite::Remove(section), name, now)
            }
            _ => {
                self.lanes_ui.remove_arm = Some((section, now));
                Output::changed()
            }
        }
    }

    /// Run one lane write on a worker and apply its snapshot.
    ///
    /// `name` is what the confirmation and the duplicate error quote.
    fn lane_job(&mut self, write: LaneWrite, name: String, now: OffsetDateTime) -> Output {
        let ticket = self.controller.begin_action();
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Lane, move || {
            let target = write.clone();
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| background::lane_write(&service, write, &moment, now));
            Done::new(JobLabel::Lane, move |state, now| {
                let mut output = Output::changed();
                match result {
                    Ok((outcome, refresh)) => {
                        if !state.controller.apply_lane_commit(ticket, refresh) {
                            output.jobs.push(state.refresh_job(now));
                        }
                        state.after_lane_write(&target, &outcome, &name);
                    }
                    Err(error) => {
                        let message = lane_error(&error, &name);
                        state.settings_ui.apply_failure(message);
                    }
                }
                output
            })
        }));
        output
    }

    /// Settle the editor after a lane write landed.
    fn after_lane_write(&mut self, write: &LaneWrite, outcome: &LaneOutcome, name: &str) {
        let notice = match (write, outcome) {
            (LaneWrite::Create(_), _) => {
                self.lanes_ui.new_lane.clear();
                Some(format!("Added the lane {name}."))
            }
            (LaneWrite::Rename(id, _), _) => {
                if self.lanes_ui.rename.as_ref().is_some_and(|(r, _)| r == id) {
                    self.lanes_ui.rename = None;
                }
                Some(format!("Renamed the lane to {name}."))
            }
            (LaneWrite::Remove(id), LaneOutcome::Removed(moved)) => {
                if self.lanes_ui.rename.as_ref().is_some_and(|(r, _)| r == id) {
                    self.lanes_ui.rename = None;
                }
                Some(removed_notice(name, *moved))
            }
            _ => None,
        };
        self.settings_ui.error = None;
        if let Some(notice) = notice {
            self.settings_ui.notice = Some(notice);
        }
        // The lane command rows follow the lane list.
        if !matches!(write, LaneWrite::Colour(..)) {
            if let Some(settings) = &self.settings_ui.state {
                self.settings_ui.section_commands = SectionCommandsState::from_commands(
                    self.controller.sections(),
                    &settings.section_commands,
                );
            }
        }
    }
}

fn removed_notice(name: &str, moved: usize) -> String {
    match moved {
        0 => format!("Removed the lane {name}."),
        1 => format!("Removed the lane {name}. 1 item went back to the Inbox."),
        n => format!("Removed the lane {name}. {n} items went back to the Inbox."),
    }
}
