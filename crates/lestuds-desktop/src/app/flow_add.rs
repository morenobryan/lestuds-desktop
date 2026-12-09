//! The Add sheet: add anything (an article, paper, video, book or project) from one place.
//!
//! The sheet's state, validation, copy and background jobs live here; the front end draws
//! the overlay and sends commands. Pasting a link starts a *preview*: the page is fetched
//! and extracted off the render thread, without saving, and fills only the fields the user
//! has not edited. A newer link retires an older preview through a generation ticket.

use std::time::Duration;

use lestuds_core::{guess_medium, ItemId, Medium, SectionId};
use time::OffsetDateTime;

use super::command::{AddFieldId, Command, FieldId};
use super::{AppState, Done, Job, JobLabel, Output, Tick, Timer};
use crate::background::{self, Preview, PreviewPage};
use crate::service::{DesktopService, NewEntry};

/// How long the link must be quiet before typing reads the page.
const PREVIEW_IDLE: Duration = Duration::from_millis(500);
/// The longest text the Length field takes (`10000m`, `1h 30m`, `1:30`).
const LENGTH_CHARS: usize = 16;

/// What the line under the link says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum LinkStatus {
    #[default]
    Idle,
    Reading,
    Filled,
    Unreadable,
    /// The link is already saved, under this title.
    Saved(String),
}

/// Which fields the user has edited; a preview never overwrites those.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)]
struct Dirty {
    title: bool,
    description: bool,
    medium: bool,
    length: bool,
}

/// The Add sheet's state.
#[derive(Debug)]
pub(super) struct AddSheet {
    open: bool,
    link: String,
    title: String,
    description: String,
    length: String,
    medium: Medium,
    lane: Option<SectionId>,
    dirty: Dirty,
    status: LinkStatus,
    /// Retires an older preview when the link changes.
    ticket: u64,
    /// Bumps on every link edit; a debounce timer fires only for the latest.
    revision: u64,
    /// The normalised link a preview was started for.
    previewed: Option<String>,
    /// The page that preview read.
    page: Option<PreviewPage>,
    focus: AddFieldId,
    saving: bool,
    error: Option<String>,
}

impl Default for AddSheet {
    fn default() -> Self {
        Self {
            open: false,
            link: String::new(),
            title: String::new(),
            description: String::new(),
            length: String::new(),
            medium: Medium::Article,
            lane: None,
            dirty: Dirty::default(),
            status: LinkStatus::Idle,
            ticket: 0,
            revision: 0,
            previewed: None,
            page: None,
            focus: AddFieldId::Link,
            saving: false,
            error: None,
        }
    }
}

impl AddSheet {
    /// Close the sheet and forget everything, retiring any preview still running.
    pub(super) fn close(&mut self) {
        let ticket = self.ticket.wrapping_add(1);
        let revision = self.revision.wrapping_add(1);
        *self = Self {
            ticket,
            revision,
            ..Self::default()
        };
    }

    pub(super) const fn is_open(&self) -> bool {
        self.open
    }

    pub(super) const fn focus(&self) -> AddFieldId {
        self.focus
    }

    pub(super) fn field_text(&self, field: AddFieldId) -> &str {
        match field {
            AddFieldId::Link => &self.link,
            AddFieldId::Title => &self.title,
            AddFieldId::Description => &self.description,
            AddFieldId::Length => &self.length,
        }
    }

    pub(super) const fn medium(&self) -> Medium {
        self.medium
    }

    pub(super) const fn lane(&self) -> Option<SectionId> {
        self.lane
    }

    pub(super) const fn saving(&self) -> bool {
        self.saving
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) const fn status(&self) -> &LinkStatus {
        &self.status
    }

    const fn takes_length(&self) -> bool {
        matches!(self.medium, Medium::Article | Medium::Paper)
    }

    /// Fill the length from the page for an article or paper, unless the user typed one.
    fn sync_length(&mut self) {
        if self.dirty.length {
            return;
        }
        self.length = match (&self.page, self.takes_length()) {
            (Some(page), true) if page.est_minutes > 0 => {
                crate::controller::estimate_input_text(page.est_minutes)
            }
            _ => String::new(),
        };
    }

    /// The saved length, read like every other estimate in the app: `45`, `45m`, `1h 30m`,
    /// `1:30` or `1.5h`.
    fn minutes(&self) -> Result<Option<u32>, &'static str> {
        let text = self.length.trim();
        if text.is_empty() {
            return Ok(None);
        }
        lestuds_core::parse_duration_minutes(text)
            .map(Some)
            .ok_or(crate::controller::ESTIMATE_HELP)
    }
}

pub(super) const fn is_add_command(command: &Command) -> bool {
    matches!(
        command,
        Command::OpenAdd
            | Command::CloseAdd
            | Command::SetAddKind { .. }
            | Command::SetAddLane { .. }
            | Command::SubmitAdd
            | Command::BeginEdit {
                field: FieldId::Add { .. }
            }
            | Command::EndEdit {
                field: FieldId::Add { .. }
            }
            | Command::SetText {
                field: FieldId::Add { .. },
                ..
            }
            | Command::Submit {
                field: FieldId::Add { .. }
            }
            | Command::CancelEdit {
                field: FieldId::Add { .. }
            }
    )
}

impl AppState {
    /// Route the Add sheet's intents.
    pub(super) fn add_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        // Only the open sheet answers, except for opening it.
        if !self.add.open && !matches!(command, Command::OpenAdd) {
            return Output::default();
        }
        match command {
            Command::OpenAdd => self.open_add(None),
            Command::CloseAdd | Command::CancelEdit { .. } => {
                self.add.close();
                Output::changed()
            }
            Command::BeginEdit {
                field: FieldId::Add { field },
            } => {
                self.add.focus = field;
                Output::changed()
            }
            Command::EndEdit {
                field: FieldId::Add {
                    field: AddFieldId::Link,
                },
            } => self.add_link_left(),
            Command::SetText {
                field: FieldId::Add { field },
                text,
            } => self.add_set_text(field, text),
            Command::SetAddKind { medium } => {
                self.add.medium = medium;
                self.add.dirty.medium = true;
                self.add.sync_length();
                Output::changed()
            }
            Command::SetAddLane { section } => {
                self.add.lane = section.filter(|id| {
                    self.controller
                        .sections()
                        .iter()
                        .any(|section| section.id == *id)
                });
                Output::changed()
            }
            Command::SubmitAdd | Command::Submit { .. } => self.submit_add(now),
            _ => Output::default(),
        }
    }

    /// Open the sheet with the link focused. `pasted` fills the link (or, when it is not a
    /// web address, the title) and starts reading the page at once.
    pub(super) fn open_add(&mut self, pasted: Option<&str>) -> Output {
        if self.add.open {
            return Output::default();
        }
        self.shortcuts_open = false;
        self.controller.close_search();
        self.controller.close_lane_picker();
        self.add.close();
        self.add.open = true;
        let mut output = Output::changed();
        if let Some(text) = pasted.map(str::trim).filter(|text| !text.is_empty()) {
            if background::normalized_link(text).is_some() {
                text.clone_into(&mut self.add.link);
                output.jobs.extend(self.start_preview());
            } else if !text.contains('\n') {
                self.add.title = text.chars().take(200).collect();
                self.add.dirty.title = true;
                self.add.focus = AddFieldId::Link;
            }
        }
        output
    }

    fn add_set_text(&mut self, field: AddFieldId, text: String) -> Output {
        self.text.record_sent(FieldId::Add { field }, &text);
        if self.add.field_text(field) == text {
            return Output::default();
        }
        match field {
            AddFieldId::Link => return self.add_set_link(text),
            AddFieldId::Title => {
                self.add.title = text;
                self.add.dirty.title = true;
            }
            AddFieldId::Description => {
                self.add.description = text;
                self.add.dirty.description = true;
            }
            AddFieldId::Length => {
                self.add.length = text
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(LENGTH_CHARS)
                    .collect();
                self.add.dirty.length = true;
            }
        }
        self.add.error = None;
        Output::changed()
    }

    /// The link changed: retire the old preview, and read the new page now when the text
    /// jumped (a paste) or after it has been quiet (typing).
    fn add_set_link(&mut self, text: String) -> Output {
        let jumped = text.chars().count() > self.add.link.chars().count() + 1;
        self.add.link = text;
        self.add.error = None;
        self.add.revision = self.add.revision.wrapping_add(1);
        let normalized = background::normalized_link(&self.add.link);
        let mut output = Output::changed();
        if normalized.is_some() && normalized == self.add.previewed {
            return output;
        }
        self.retire_preview();
        if normalized.is_none() {
            return output;
        }
        if jumped {
            output.jobs.extend(self.start_preview());
        } else {
            output.timers.push(Timer {
                after: PREVIEW_IDLE,
                tick: Tick::AddPreview {
                    revision: self.add.revision,
                },
            });
        }
        output
    }

    /// Focus left the link: read the page now rather than waiting for the idle timer.
    fn add_link_left(&mut self) -> Output {
        let normalized = background::normalized_link(&self.add.link);
        if normalized.is_none() || normalized == self.add.previewed {
            return Output::default();
        }
        let mut output = Output::changed();
        output.jobs.extend(self.start_preview());
        output
    }

    /// The idle timer fired: read the page if the link has not changed since.
    pub(super) fn add_preview_due(&mut self, revision: u64) -> Output {
        if !self.add.open || revision != self.add.revision {
            return Output::default();
        }
        let normalized = background::normalized_link(&self.add.link);
        if normalized.is_none() || normalized == self.add.previewed {
            return Output::default();
        }
        let mut output = Output::changed();
        output.jobs.extend(self.start_preview());
        output
    }

    /// Drop whatever the last preview found; the fields it filled stay.
    fn retire_preview(&mut self) {
        self.add.ticket = self.add.ticket.wrapping_add(1);
        self.add.previewed = None;
        self.add.page = None;
        self.add.status = LinkStatus::Idle;
        self.add.sync_length();
    }

    /// Guess the kind and read the page in the background.
    fn start_preview(&mut self) -> Option<Job> {
        let link = background::normalized_link(&self.add.link)?;
        self.add.ticket = self.add.ticket.wrapping_add(1);
        let ticket = self.add.ticket;
        self.add.previewed = Some(link.clone());
        self.add.page = None;
        self.add.status = LinkStatus::Reading;
        if !self.add.dirty.medium {
            self.add.medium = guess_medium(&link);
        }
        self.add.sync_length();
        let service_handle = self.controller.service_handle();
        Some(Job::new(JobLabel::AddPreview, move || {
            let preview = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .map(|service| background::preview_link_live(&service, &link));
            Done::new(JobLabel::AddPreview, move |state, _| {
                state.apply_preview(ticket, preview.ok())
            })
        }))
    }

    /// Fill the fields the user has not edited, unless a newer link retired this preview.
    fn apply_preview(&mut self, ticket: u64, preview: Option<Preview>) -> Output {
        if !self.add.open || ticket != self.add.ticket {
            return Output::default();
        }
        let Some(Preview {
            link,
            existing,
            page,
        }) = preview
        else {
            self.add.status = LinkStatus::Unreadable;
            return Output::changed();
        };
        if self.add.previewed.as_deref() != Some(link.as_str()) {
            return Output::default();
        }
        if let Some(title) = existing {
            self.add.status = LinkStatus::Saved(title);
            return Output::changed();
        }
        match page {
            Ok(page) => {
                if !self.add.dirty.title && !page.title.trim().is_empty() {
                    page.title.trim().clone_into(&mut self.add.title);
                }
                if !self.add.dirty.description {
                    if let Some(description) = &page.description {
                        description.clone_into(&mut self.add.description);
                    }
                }
                self.add.page = Some(page);
                self.add.sync_length();
                self.add.status = LinkStatus::Filled;
            }
            Err(_) => self.add.status = LinkStatus::Unreadable,
        }
        Output::changed()
    }

    /// Validate the sheet and save it in one store transaction.
    fn submit_add(&mut self, now: OffsetDateTime) -> Output {
        if self.add.saving {
            return Output::default();
        }
        let entry = match self.add_entry() {
            Ok(entry) => entry,
            Err(message) => {
                self.add.error = Some(message.to_owned());
                return Output::changed();
            }
        };
        if !self.controller.begin_capture() {
            return Output::changed();
        }
        self.add.saving = true;
        self.add.error = None;
        let generation = self.controller.begin_action();
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let id = entry.id;
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Capture, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| background::create_entry(&service, entry, &moment, now));
            Done::new(JobLabel::Capture, move |state, now| match result {
                Ok((outcome, refresh)) => {
                    state.controller.apply_capture_commit_of(
                        generation,
                        outcome,
                        refresh,
                        Some(id),
                    );
                    state.add.close();
                    state.rearm_notice();
                    let mut output = Output::changed();
                    output.jobs.push(state.extract_job(now));
                    output
                }
                Err(error) => {
                    state.controller.fail_capture(generation, &error);
                    state.controller.clear_error();
                    state.add.saving = false;
                    state.add.error = Some(error.to_string());
                    Output::changed()
                }
            })
        }));
        output
    }

    /// The item the sheet would save, or what is wrong with it, in plain words.
    fn add_entry(&self) -> Result<NewEntry, &'static str> {
        let add = &self.add;
        let typed = add.link.trim();
        let link = if typed.is_empty() {
            None
        } else {
            Some(
                background::normalized_link(typed)
                    .ok_or("That doesn't look like a web address. Paste a full link, like https://example.com/article.")?,
            )
        };
        let title = add.title.trim();
        if link.is_none() {
            if title.is_empty() {
                return Err("Add a title, or paste a link.");
            }
            if matches!(add.medium, Medium::Article | Medium::Paper | Medium::Video) {
                return Err("Articles, papers and videos need a link. Paste one, or choose Book, Project, Course or Podcast.");
            }
        }
        let est_minutes = add.minutes()?.filter(|_| add.dirty.length);
        let page = add
            .page
            .as_ref()
            .filter(|_| link.is_some() && add.previewed == link && add.takes_length());
        let title = if title.is_empty() {
            page.map_or_else(String::new, |page| page.title.trim().to_owned())
        } else {
            title.to_owned()
        };
        Ok(NewEntry {
            id: ItemId::new(),
            link,
            title,
            notes: Some(add.description.trim().to_owned()).filter(|notes| !notes.is_empty()),
            medium: add.medium,
            est_minutes,
            section: add.lane,
            content: page.map(|page| page.write.clone()),
        })
    }
}
