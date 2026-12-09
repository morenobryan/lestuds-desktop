//! Non-article detail screens and their field editors.

use super::{normalized_key, ActionTicket, Controller, KeyAction, Refresh, View};
use crate::background;
use crate::service::{DesktopError, DesktopService, DetailSnapshot};
use lestuds_core::{parse_duration_minutes, Item, ItemId, Medium};
use time::OffsetDateTime;

/// What an unreadable estimate says.
pub const ESTIMATE_HELP: &str = "Use minutes, like 45 or 1h30.";

/// An estimate as the text an editor starts with (`45m`, `2h`, `1h 30m`); the parser reads it back.
pub fn estimate_input_text(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// One editable field on a non-article detail screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailField {
    /// A video's or paper's manual position hint.
    PositionHint,
    /// A book's current page.
    Page,
    /// A book's total pages.
    TotalPages,
    /// A project's plain-text notes.
    Notes,
    /// The estimate, in minutes; every kind has it.
    Estimate,
    /// A course's progress, in percent.
    Progress,
}

/// The interactive state of one non-article detail screen.
///
/// The item is a snapshot taken when the screen opened or after a committed
/// write; the render path never reads SQLite. Inputs hold the editable text and
/// are only reset after a successful write or a fresh route, so a rejected
/// value keeps its text for correction.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailState {
    /// The current item row.
    pub item: Item,
    /// The section display name, when the item is filed.
    pub section_name: Option<String>,
    /// The field that currently owns keyboard input, if any.
    pub active: Option<DetailField>,
    /// Editable position hint text.
    pub position_input: String,
    /// Editable current-page text.
    pub page_input: String,
    /// Editable total-pages text.
    pub total_input: String,
    /// Editable notes text.
    pub notes_input: String,
    /// Editable estimate text.
    pub estimate_input: String,
    /// Editable course progress text, in percent.
    pub progress_input: String,
    /// A field-level validation or write error.
    pub error: Option<String>,
}

impl DetailState {
    /// Build a detail state from one service snapshot.
    #[must_use]
    pub fn from_snapshot(snapshot: DetailSnapshot) -> Self {
        let mut state = Self {
            item: snapshot.item,
            section_name: snapshot.section_name,
            active: None,
            position_input: String::new(),
            page_input: String::new(),
            total_input: String::new(),
            notes_input: String::new(),
            estimate_input: String::new(),
            progress_input: String::new(),
            error: None,
        };
        state.reset_inputs();
        state
    }

    /// Replace the item after a committed write and clear the active field.
    pub(super) fn apply_item(&mut self, item: Item, section_name: Option<String>) {
        self.item = item;
        self.section_name = section_name;
        self.active = None;
        self.error = None;
        self.reset_inputs();
    }

    pub(super) fn committed_total(&self) -> String {
        self.item
            .total_pages
            .map_or_else(String::new, |total| total.to_string())
    }

    pub(super) fn committed_page(&self) -> String {
        self.item.total_pages.map_or_else(String::new, |total| {
            let page = (self.item.progress * f64::from(total)).round();
            format!("{page:.0}")
        })
    }

    pub(super) fn committed_progress(&self) -> String {
        format!("{:.0}", self.item.progress * 100.0)
    }

    pub(super) fn reset_inputs(&mut self) {
        self.progress_input = self.committed_progress();
        self.position_input = self.item.position_hint.clone().unwrap_or_default();
        self.total_input = self.committed_total();
        self.page_input = self.committed_page();
        self.notes_input = self.item.notes.clone().unwrap_or_default();
        self.estimate_input = self
            .item
            .est_minutes
            .map_or_else(String::new, estimate_input_text);
    }

    /// The editable text for one field.
    #[must_use]
    pub fn input(&self, field: DetailField) -> &str {
        match field {
            DetailField::PositionHint => &self.position_input,
            DetailField::Page => &self.page_input,
            DetailField::TotalPages => &self.total_input,
            DetailField::Notes => &self.notes_input,
            DetailField::Estimate => &self.estimate_input,
            DetailField::Progress => &self.progress_input,
        }
    }

    pub(super) const fn input_mut(&mut self, field: DetailField) -> &mut String {
        match field {
            DetailField::PositionHint => &mut self.position_input,
            DetailField::Page => &mut self.page_input,
            DetailField::TotalPages => &mut self.total_input,
            DetailField::Notes => &mut self.notes_input,
            DetailField::Estimate => &mut self.estimate_input,
            DetailField::Progress => &mut self.progress_input,
        }
    }

    /// Whether this medium has the given detail field.
    #[must_use]
    pub fn supports(&self, field: DetailField) -> bool {
        match field {
            DetailField::PositionHint => {
                matches!(
                    self.item.medium,
                    Medium::Video | Medium::Paper | Medium::Podcast
                )
            }
            DetailField::Page | DetailField::TotalPages => self.item.medium == Medium::Book,
            DetailField::Notes => matches!(self.item.medium, Medium::Project | Medium::Course),
            DetailField::Estimate => true,
            DetailField::Progress => self.item.medium == Medium::Course,
        }
    }
}

/// One validated detail write prepared for a background task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailWrite {
    /// Save a video's or paper's manual position hint.
    PositionHint {
        /// The item being edited.
        id: ItemId,
        /// The trimmed hint text; an empty value clears the column.
        hint: String,
    },
    /// Save a book's page and total.
    Pages {
        /// The item being edited.
        id: ItemId,
        /// The current page.
        page: u32,
        /// The positive total.
        total: u32,
    },
    /// Save a course's progress.
    Progress {
        /// The item being edited.
        id: ItemId,
        /// Whole percent, 0 to 100.
        percent: u8,
    },
    /// Save a project's plain-text notes.
    Notes {
        /// The item being edited.
        id: ItemId,
        /// The notes text; an empty value clears them.
        notes: String,
    },
    /// Save the estimate.
    Estimate {
        /// The item being edited.
        id: ItemId,
        /// The parsed minutes; `None` clears the estimate.
        minutes: Option<u32>,
    },
}

impl DetailWrite {
    /// The item this write targets.
    #[must_use]
    pub const fn id(&self) -> ItemId {
        match self {
            Self::PositionHint { id, .. }
            | Self::Pages { id, .. }
            | Self::Progress { id, .. }
            | Self::Notes { id, .. }
            | Self::Estimate { id, .. } => *id,
        }
    }
}

/// Accept only `http` and `https` links for the system opener.
///
/// # Errors
///
/// Returns a user-facing notice for any other scheme, a missing host,
/// whitespace or control characters.
pub fn external_open_url(url: &str) -> Result<&str, &'static str> {
    const REFUSED: &str = "Only http and https links can be opened externally.";
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or(REFUSED)?;
    if rest.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(REFUSED);
    }
    Ok(url)
}

impl Controller {
    /// The item shown on the non-article detail route.
    ///
    /// This is the loaded detail snapshot's id, never a separately stored route
    /// value, so leaving Detail (which drops the snapshot) cannot leave a stale
    /// id behind.
    #[must_use]
    pub fn detail_item(&self) -> Option<ItemId> {
        self.detail.as_ref().map(|detail| detail.item.id)
    }

    /// The open non-article detail state, if any.
    #[must_use]
    pub const fn detail(&self) -> Option<&DetailState> {
        self.detail.as_ref()
    }

    /// Mutable access for native text controls and tests.
    #[must_use]
    pub const fn detail_mut(&mut self) -> Option<&mut DetailState> {
        self.detail.as_mut()
    }

    /// The active detail field, if the screen owns a text editor.
    #[must_use]
    pub fn detail_active(&self) -> Option<DetailField> {
        self.detail.as_ref().and_then(|detail| detail.active)
    }

    /// The detail item's URL, the target of the external-open action.
    #[must_use]
    pub fn detail_url(&self) -> Option<&str> {
        self.detail
            .as_ref()
            .and_then(|detail| detail.item.url.as_deref())
    }

    /// The validated URL for the external-open action.
    ///
    /// Anything that is not an `http` or `https` link records a notice and
    /// returns `None`, so the shell never hands another scheme to `open`.
    pub fn detail_external_target(&mut self) -> Option<String> {
        let url = self.detail_url()?;
        match external_open_url(url) {
            Ok(url) => Some(url.to_owned()),
            Err(notice) => {
                self.notice = Some(notice.to_owned());
                None
            }
        }
    }

    /// Validate a link the user clicked before it is handed to the system.
    ///
    /// Anything that is not an `http` or `https` link records the same notice
    /// [`Controller::detail_external_target`] does and returns `None`.
    pub fn open_link_target(&mut self, url: &str) -> Option<String> {
        match external_open_url(url) {
            Ok(url) => Some(url.to_owned()),
            Err(notice) => {
                self.notice = Some(notice.to_owned());
                None
            }
        }
    }

    /// Load a non-article item's detail screen by id.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::detail`] or a refresh error.
    pub fn open_detail(
        &mut self,
        service: &DesktopService,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let ticket = self.begin_action();
        let result = background::detail(service, id, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_detail_commit(ticket, snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a detail-load snapshot only if its ticket is still current.
    ///
    /// The store refresh always lands for a current ticket, but the detail
    /// route is applied only when nothing has left Detail since the load began;
    /// a commit never changes the view on its own authority.
    pub fn apply_detail_commit(
        &mut self,
        ticket: ActionTicket,
        snapshot: DetailSnapshot,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if ticket.action <= self.detail_floor {
            return false;
        }
        self.detail = Some(DetailState::from_snapshot(snapshot));
        self.note_back_list();
        self.view = View::Detail;
        self.dismiss_search();
        self.error = None;
        true
    }

    /// Drop the detail route and invalidate every detail result in flight.
    pub(super) fn drop_detail(&mut self) {
        self.detail = None;
        self.detail_floor = self.action_generation;
    }

    /// Whether the open detail item accepts mark watched/read.
    #[must_use]
    pub fn can_mark_consumed(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            matches!(
                detail.item.medium,
                Medium::Video | Medium::Paper | Medium::Podcast
            )
        })
    }

    /// Append pasted text to the active detail field.
    ///
    /// Detail fields are single-line, so every control character (newlines
    /// included) is dropped. Returns `false` when no field owns the keyboard,
    /// leaving the caller free to route the paste elsewhere.
    pub fn append_detail_text(&mut self, text: &str) -> bool {
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        let Some(field) = detail.active else {
            return false;
        };
        detail
            .input_mut(field)
            .extend(text.chars().filter(|character| !character.is_control()));
        detail.error = None;
        true
    }

    /// Leave the detail screen without a store write.
    pub fn close_detail(&mut self) {
        self.drop_detail();
        if self.view == View::Detail {
            self.view = self.back_list;
        }
    }

    /// Focus one editable detail field, if the medium has it.
    ///
    /// The input is restored from the committed item, so a cancelled or
    /// rejected edit starts again from the stored value.
    pub fn detail_begin_edit(&mut self, field: DetailField) -> bool {
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        if !detail.supports(field) {
            return false;
        }
        let switching_pages = matches!(
            detail.active,
            Some(DetailField::Page | DetailField::TotalPages)
        ) && matches!(field, DetailField::Page | DetailField::TotalPages);
        detail.active = Some(field);
        detail.error = None;
        match field {
            DetailField::PositionHint => {
                detail.position_input = detail.item.position_hint.clone().unwrap_or_default();
            }
            DetailField::Notes => {
                detail.notes_input = detail.item.notes.clone().unwrap_or_default();
            }
            DetailField::Estimate => {
                detail.estimate_input = detail
                    .item
                    .est_minutes
                    .map_or_else(String::new, estimate_input_text);
            }
            DetailField::Progress => detail.progress_input = detail.committed_progress(),
            DetailField::Page | DetailField::TotalPages => {
                // Page and total are one write: a fresh edit restarts both from
                // the committed item, but moving between them keeps what was typed.
                if !switching_pages {
                    detail.page_input = detail.committed_page();
                    detail.total_input = detail.committed_total();
                }
            }
        }
        true
    }

    /// Replace one detail field's input with `text`, dropping control characters.
    ///
    /// The native text field owns the string while it is focused; this adopts
    /// whatever it last sent and clears the field error. Returns `false` when
    /// `field` is not the active field, leaving the input untouched.
    pub fn set_detail_input(&mut self, field: DetailField, text: &str) -> bool {
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        if detail.active != Some(field) {
            return false;
        }
        *detail.input_mut(field) = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        detail.error = None;
        true
    }

    /// Stop editing the active detail field without discarding the item.
    pub fn detail_cancel_edit(&mut self) {
        if let Some(detail) = self.detail.as_mut() {
            detail.active = None;
            detail.error = None;
        }
    }

    /// Handle one key while a detail field owns the keyboard.
    pub fn detail_input_key(&mut self, key: &str) -> KeyAction {
        let Some(detail) = self.detail.as_mut() else {
            return KeyAction::None;
        };
        let Some(field) = detail.active else {
            return KeyAction::None;
        };
        match normalized_key(key) {
            "enter" | "Enter" => KeyAction::SaveDetailField,
            "escape" | "Escape" => {
                detail.active = None;
                detail.error = None;
                KeyAction::None
            }
            "tab" | "Tab" | "\t" => {
                // Page and total are one write, so Tab walks between them
                // keeping what was typed; other fields have nothing to tab to.
                let other = match field {
                    DetailField::Page => Some(DetailField::TotalPages),
                    DetailField::TotalPages => Some(DetailField::Page),
                    DetailField::PositionHint
                    | DetailField::Notes
                    | DetailField::Estimate
                    | DetailField::Progress => None,
                };
                if let Some(other) = other {
                    self.detail_begin_edit(other);
                }
                KeyAction::None
            }
            "backspace" | "Backspace" => {
                detail.input_mut(field).pop();
                KeyAction::None
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if !character.is_control() {
                        detail.input_mut(field).push(character);
                        detail.error = None;
                    }
                }
                KeyAction::None
            }
        }
    }

    /// Persist the active detail field through the narrow store method.
    ///
    /// Page fields are validated before any write: both values must parse,
    /// the total must be positive, and the page may not exceed it. A rejected
    /// value records an inline error and leaves the editor open with its text.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store write or the refresh read.
    pub fn detail_save_active(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(write) = self.prepare_detail_write() else {
            return Ok(());
        };
        let id = write.id();
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let ticket = self.begin_action();
        let result = match write {
            DetailWrite::PositionHint { id, hint } => background::detail_set_position_hint(
                service,
                id,
                Some(hint.as_str()),
                &self.moment,
                now,
            ),
            DetailWrite::Pages { id, page, total } => {
                background::detail_set_pages(service, id, page, total, &self.moment, now)
            }
            DetailWrite::Progress { id, percent } => {
                background::detail_set_progress(service, id, percent, &self.moment, now)
            }
            DetailWrite::Notes { id, notes } => {
                background::detail_set_notes(service, id, Some(notes.as_str()), &self.moment, now)
            }
            DetailWrite::Estimate { id, minutes } => {
                background::detail_set_estimate(service, id, minutes, &self.moment, now)
            }
        };
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_detail_write_commit(ticket, snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_detail_error(&error);
                Err(error)
            }
        }
    }

    /// Validate and prepare the active detail field for a background write.
    ///
    /// Returns `None` when no field is active or the page fields do not parse;
    /// a page validation failure is recorded inline and writes nothing. The
    /// native shell calls this on the render thread, then runs the returned
    /// write on its executor.
    #[must_use]
    pub fn prepare_detail_write(&mut self) -> Option<DetailWrite> {
        let progress_text = self.detail.as_ref().map_or_default(|detail| {
            detail
                .progress_input
                .trim()
                .trim_end_matches('%')
                .trim()
                .to_owned()
        });
        let (field, id, hint, notes, page_text, total_text, estimate_text) = {
            let detail = self.detail.as_ref()?;
            (
                detail.active?,
                detail.item.id,
                detail.position_input.trim().to_owned(),
                detail.notes_input.clone(),
                detail.page_input.trim().to_owned(),
                detail.total_input.trim().to_owned(),
                detail.estimate_input.trim().to_owned(),
            )
        };
        match field {
            DetailField::PositionHint => Some(DetailWrite::PositionHint { id, hint }),
            DetailField::Notes => Some(DetailWrite::Notes { id, notes }),
            DetailField::Progress => match progress_text.parse::<u8>() {
                Ok(percent) if percent <= 100 => Some(DetailWrite::Progress { id, percent }),
                _ => {
                    self.set_detail_error("Enter a whole percent from 0 to 100.");
                    None
                }
            },
            DetailField::Estimate => {
                // Empty clears the estimate; anything else must be a duration.
                let minutes = if estimate_text.is_empty() {
                    None
                } else if let Some(minutes) = parse_duration_minutes(&estimate_text) {
                    Some(minutes)
                } else {
                    self.set_detail_error(ESTIMATE_HELP);
                    return None;
                };
                Some(DetailWrite::Estimate { id, minutes })
            }
            DetailField::Page | DetailField::TotalPages => {
                let (Ok(page), Ok(total)) = (page_text.parse::<u32>(), total_text.parse::<u32>())
                else {
                    self.set_detail_error("Enter whole numbers for page and total.");
                    return None;
                };
                if total == 0 || page > total {
                    self.set_detail_error("The page must be between 0 and the total.");
                    return None;
                }
                Some(DetailWrite::Pages { id, page, total })
            }
        }
    }

    /// Record a detail write failure inline and in the error banner.
    pub fn report_detail_error(&mut self, error: &DesktopError) {
        self.report_error(error);
        self.set_detail_error(error.to_string());
    }

    pub(super) fn set_detail_error(&mut self, message: impl Into<String>) {
        if let Some(detail) = self.detail.as_mut() {
            detail.error = Some(message.into());
        }
    }

    /// Apply a committed detail write if its ticket is still current.
    pub fn apply_detail_write_commit(
        &mut self,
        ticket: ActionTicket,
        snapshot: DetailSnapshot,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if ticket.action <= self.detail_floor {
            return false;
        }
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        if detail.item.id != snapshot.item.id {
            return false;
        }
        detail.apply_item(snapshot.item, snapshot.section_name);
        self.error = None;
        true
    }

    /// Mark a video or paper watched/read at full progress.
    ///
    /// # Errors
    ///
    /// Returns a state, progress or refresh error.
    pub fn detail_mark_consumed(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(detail) = self.detail.as_ref() else {
            return Ok(());
        };
        if !matches!(
            detail.item.medium,
            Medium::Video | Medium::Paper | Medium::Podcast
        ) {
            self.notice = Some(
                "Mark read, watched or listened works on papers, videos and podcasts.".to_owned(),
            );
            return Ok(());
        }
        let id = detail.item.id;
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let ticket = self.begin_action();
        let result = background::detail_mark_consumed(service, id, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_detail_write_commit(ticket, snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_detail_error(&error);
                Err(error)
            }
        }
    }
}
