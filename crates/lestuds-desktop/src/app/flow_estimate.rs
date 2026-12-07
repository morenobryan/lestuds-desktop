//! Editing an item's estimate: the right-click presets and the small Estimate sheet.
//!
//! The sheet's state and validation live here; the front end draws it and sends commands.
//! A saved estimate goes through `Store::update_metadata` on a worker, then the bench
//! re-ranks from the refreshed snapshot.

use lestuds_core::{parse_duration_minutes, ItemId, MAX_ESTIMATE_MINUTES};
use time::OffsetDateTime;

use super::command::{Command, FieldId};
use super::view::duration_label;
use super::{AppState, Done, Job, JobLabel, Output};
use crate::background;
use crate::controller::{estimate_input_text, ESTIMATE_HELP};
use crate::service::DesktopService;

/// The estimate sheet's state.
#[derive(Debug, Default)]
pub(super) struct EstimateSheet {
    item: Option<ItemId>,
    title: String,
    text: String,
    error: Option<String>,
    saving: bool,
}

impl EstimateSheet {
    pub(super) fn close(&mut self) {
        *self = Self::default();
    }

    pub(super) const fn is_open(&self) -> bool {
        self.item.is_some()
    }

    pub(super) fn title(&self) -> &str {
        &self.title
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) const fn saving(&self) -> bool {
        self.saving
    }
}

pub(super) const fn is_estimate_command(command: &Command) -> bool {
    matches!(
        command,
        Command::SetItemEstimate { .. }
            | Command::OpenEstimate { .. }
            | Command::CloseEstimate
            | Command::SubmitEstimate
            | Command::BeginEdit {
                field: FieldId::Estimate
            }
            | Command::EndEdit {
                field: FieldId::Estimate
            }
            | Command::SetText {
                field: FieldId::Estimate,
                ..
            }
            | Command::Submit {
                field: FieldId::Estimate
            }
            | Command::CancelEdit {
                field: FieldId::Estimate
            }
    )
}

/// The confirmation after a change.
fn notice(minutes: Option<u32>) -> String {
    minutes.map_or_else(
        || "Estimate cleared".to_owned(),
        |minutes| format!("Estimate set to {}", duration_label(minutes)),
    )
}

impl AppState {
    /// Route the estimate intents.
    pub(super) fn estimate_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::SetItemEstimate { id, minutes } => {
                self.set_item_estimate(id, minutes, false, now)
            }
            Command::OpenEstimate { id } => self.open_estimate(id),
            // The other intents belong to the open sheet.
            _ if !self.estimate.is_open() => Output::default(),
            Command::CloseEstimate | Command::CancelEdit { .. } => {
                self.estimate.close();
                Output::changed()
            }
            Command::SetText { text, .. } => {
                self.text.record_sent(FieldId::Estimate, &text);
                if self.estimate.text != text {
                    self.estimate.text = text.chars().filter(|c| !c.is_control()).collect();
                    self.estimate.error = None;
                }
                Output::changed()
            }
            Command::SubmitEstimate | Command::Submit { .. } => self.submit_estimate(now),
            _ => Output::default(),
        }
    }

    /// Open the sheet for a bench or inbox row, prefilled with its estimate.
    fn open_estimate(&mut self, id: ItemId) -> Output {
        if self.estimate.is_open() || self.add.is_open() {
            return Output::default();
        }
        let row = self
            .controller
            .inbox()
            .iter()
            .find(|item| item.id == id)
            .map(|item| (item.title.clone(), item.est_minutes))
            .or_else(|| self.controller.bench_row_estimate(id));
        let Some((title, minutes)) = row else {
            return Output::default();
        };
        self.shortcuts_open = false;
        self.controller.close_search();
        self.controller.close_lane_picker();
        self.estimate = EstimateSheet {
            item: Some(id),
            title,
            text: minutes.map_or_else(String::new, estimate_input_text),
            error: None,
            saving: false,
        };
        Output::changed()
    }

    /// Parse the sheet and save it; an unreadable entry keeps the sheet open.
    fn submit_estimate(&mut self, now: OffsetDateTime) -> Output {
        if self.estimate.saving {
            return Output::default();
        }
        let Some(id) = self.estimate.item else {
            return Output::default();
        };
        let Some(minutes) = parse_duration_minutes(&self.estimate.text) else {
            self.estimate.error = Some(ESTIMATE_HELP.to_owned());
            return Output::changed();
        };
        self.set_item_estimate(id, Some(minutes), true, now)
    }

    fn set_item_estimate(
        &mut self,
        id: ItemId,
        minutes: Option<u32>,
        from_sheet: bool,
        now: OffsetDateTime,
    ) -> Output {
        if minutes.is_some_and(|minutes| !(1..=MAX_ESTIMATE_MINUTES).contains(&minutes)) {
            self.controller.set_transient_notice(ESTIMATE_HELP);
            self.rearm_notice();
            return Output::changed();
        }
        let known = self.controller.bench_position(id).is_some()
            || self.controller.inbox().iter().any(|item| item.id == id);
        if !known {
            if from_sheet {
                self.estimate.close();
            }
            return Output::changed();
        }
        if from_sheet {
            self.estimate.saving = true;
            self.estimate.error = None;
        }
        let text = notice(minutes);
        let ticket = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Estimate, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::set_estimate(&service, id, minutes, &moment, now));
            Done::new(JobLabel::Estimate, move |state, now| {
                let mut output = Output::changed();
                match result {
                    Ok((changed, refresh)) => {
                        let shown = changed.then_some(text.as_str());
                        if state.controller.apply_retag_commit(ticket, refresh, shown) {
                            if changed {
                                state.rearm_notice();
                            }
                        } else {
                            output.jobs.push(state.refresh_job(now));
                        }
                        if from_sheet {
                            state.estimate.close();
                        }
                    }
                    Err(error) => {
                        if from_sheet {
                            state.estimate.saving = false;
                            state.estimate.error = Some(error.to_string());
                        } else if state.controller.report_retag_error(ticket, &error) {
                            state.rearm_notice();
                        }
                    }
                }
                output
            })
        }));
        output
    }
}

#[cfg(test)]
mod tests {
    use lestuds_core::parse_duration_minutes;

    use crate::controller::estimate_input_text;

    #[test]
    fn the_prefilled_text_reads_back_to_the_same_minutes() {
        assert_eq!(estimate_input_text(5), "5m");
        assert_eq!(estimate_input_text(60), "1h");
        assert_eq!(estimate_input_text(90), "1h 30m");
        for minutes in [1, 45, 59, 60, 61, 120, 605, 10_000] {
            assert_eq!(
                parse_duration_minutes(&estimate_input_text(minutes)),
                Some(minutes)
            );
        }
    }
}
