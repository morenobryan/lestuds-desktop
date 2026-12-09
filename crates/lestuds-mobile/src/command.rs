//! The write side and the router. Each command is one narrow call into the service
//! layer; the state machine and the store own every rule.

use lestuds_core::{parse_duration_minutes, ItemId, ItemState, SectionId, MAX_ESTIMATE_MINUTES};
use lestuds_desktop::app::view::duration_label;
use lestuds_desktop::background::{normalized_link, UndoAction};
use lestuds_desktop::{DesktopError, NewEntry};
use lestuds_store::{InsertOutcome, MoveDirection, MoveOutcome};
use time::Duration;

use crate::captures::MAX_DEFAULT_MINUTES;
use crate::error::MobileError;
use crate::labels::{item_id, parse_instant, section_id};
use crate::protocol::{Direction, Done, Request, Response, SnoozePreset, UndoInfo};
use crate::MobileCore;

const ESTIMATE_HELP: &str = "Use minutes, like 45 or 1h30.";

/// The Mac's snooze: a day.
const DEFAULT_SNOOZE: Duration = Duration::hours(24);

impl MobileCore {
    #[allow(clippy::too_many_lines)] // One arm per request: a router, not logic.
    pub(crate) fn handle(&self, request: Request) -> Result<Response, MobileError> {
        Ok(match request {
            // queries
            Request::Bench {
                minutes,
                place,
                lane,
            } => Response::Bench(Box::new(self.bench(minutes, place, lane.as_deref())?)),
            Request::Lanes => {
                let (lanes, inbox_count) = self.lanes_view()?;
                Response::Lanes { lanes, inbox_count }
            }
            Request::LaneItems { lane } => Response::LaneItems(Box::new(self.lane_items(&lane)?)),
            Request::Inbox => Response::Inbox(Box::new(self.inbox_view()?)),
            Request::Library { status, lane } => {
                Response::Library(Box::new(self.library_view(status, lane.as_deref())?))
            }
            Request::Item { id } => Response::Item(Box::new(self.item_detail(&id)?)),
            Request::Reader { id } => Response::Reader(Box::new(self.reader_view(&id)?)),
            Request::Search { query, limit } => {
                Response::Search(Box::new(self.search_view(&query, limit)?))
            }
            Request::Settings => Response::Settings(Box::new(self.settings_view())),

            // item commands
            Request::CaptureLink { url, medium } => Response::Ok(self.capture_link(&url, medium)?),
            Request::AddEntry {
                title,
                medium,
                lane,
                minutes,
                url,
                notes,
            } => Response::Ok(self.add_entry(
                title,
                medium,
                lane.as_deref(),
                minutes,
                url.as_deref(),
                notes,
            )?),
            Request::Complete { id } => Response::Ok(self.complete(&id)?),
            Request::Snooze { id, until, preset } => {
                Response::Ok(self.snooze(&id, until.as_deref(), preset)?)
            }
            Request::Undo { token } | Request::Restore { token } => {
                Response::Ok(self.undo(&token)?)
            }
            Request::Triage { id, lane, minutes } => {
                Response::Ok(self.triage(&[id], &lane, minutes)?)
            }
            Request::TriageMany { ids, lane, minutes } => {
                Response::Ok(self.triage(&ids, &lane, minutes)?)
            }
            Request::SetEstimate { id, minutes, text } => {
                Response::Ok(self.set_estimate(&id, minutes, text.as_deref())?)
            }
            Request::SetNotes { id, notes } => {
                let id = item_id(&id)?;
                self.service
                    .set_detail_notes(id, notes.as_deref(), Self::now())?;
                Response::Ok(Done::changed(id))
            }
            Request::SetPositionHint { id, hint } => {
                let id = item_id(&id)?;
                self.service
                    .set_position_hint(id, hint.as_deref(), Self::now())?;
                Response::Ok(Done::changed(id))
            }
            Request::SetPages {
                id,
                page,
                total_pages,
            } => {
                let id = item_id(&id)?;
                self.service.set_pages(id, page, total_pages, Self::now())?;
                Response::Ok(Done::changed(id))
            }
            Request::SetCourseProgress { id, percent } => {
                let id = item_id(&id)?;
                self.service.set_course_progress(id, percent, Self::now())?;
                Response::Ok(Done::changed(id))
            }
            Request::MarkConsumed { id } => {
                let id = item_id(&id)?;
                self.service.mark_consumed(id, Self::now())?;
                Response::Ok(Done::changed(id))
            }
            Request::SetMedium { id, medium } => {
                let id = item_id(&id)?;
                let changed = self.service.set_medium(id, medium, Self::now())?;
                Response::Ok(Done::flag(id, changed))
            }
            Request::MoveToLane { id, lane } => {
                let (id, lane) = (item_id(&id)?, section_id(&lane)?);
                let changed = self.service.refile_item(id, lane, Self::now())?;
                Response::Ok(Done::flag(id, changed))
            }
            Request::BackToInbox { id } => {
                let id = item_id(&id)?;
                let changed = self.service.bring_back_to_inbox(id, Self::now())?;
                Response::Ok(Done::flag(id, changed))
            }
            Request::MoveItem { id, before, after } => {
                Response::Ok(self.reorder(&id, before.as_deref(), after.as_deref())?)
            }
            Request::Delete { id } => Response::Ok(self.delete(&id)?),
            Request::RetryExtraction { id } => {
                let id = item_id(&id)?;
                let queued = self.service.store().retry_extraction(id, Self::now())?;
                self.wake_worker();
                Response::Ok(Done::flag(id, queued))
            }
            Request::SaveProgress { id, fraction } => {
                let id = item_id(&id)?;
                self.service.save_progress(id, fraction, Self::now())?;
                Response::Ok(Done::default())
            }

            // lanes
            Request::CreateLane { name } => {
                let lane = self.service.create_lane(&name)?;
                Response::Ok(Done {
                    id: Some(lane.id.to_string()),
                    ..Done::default()
                })
            }
            Request::RenameLane { id, name } => {
                let lane = self.service.rename_lane(section_id(&id)?, &name)?;
                Response::Ok(Done {
                    id: Some(lane.id.to_string()),
                    ..Done::default()
                })
            }
            Request::SetLaneColour { id, colour } => {
                self.service.set_lane_colour(section_id(&id)?, colour)?;
                Response::Ok(Done::default())
            }
            Request::SetFocus { lane } => {
                let lane = lane.as_deref().map(section_id).transpose()?;
                self.service.set_focus(lane)?;
                Response::Ok(Done::default())
            }
            Request::MoveLane { id, direction } => {
                let direction = match direction {
                    Direction::Up => MoveDirection::Up,
                    Direction::Down => MoveDirection::Down,
                };
                let moved = self.service.move_lane(section_id(&id)?, direction)?;
                Response::Ok(Done {
                    changed: Some(moved),
                    ..Done::default()
                })
            }
            Request::RemoveLane { id } => {
                let archived = self.service.remove_lane(section_id(&id)?, Self::now())?;
                Response::Ok(Done {
                    count: Some(archived.moved.len()),
                    ..Done::default()
                })
            }

            // settings
            Request::SetReaderSettings {
                font_size,
                line_width,
            } => {
                let mut config = lestuds_store::config::Config::load(&self.home)?;
                if let Some(size) = font_size {
                    config.reader_font_size = size;
                }
                if let Some(width) = line_width {
                    config.reader_line_width = width;
                }
                config.save(&self.home)?;
                Response::Ok(Done::default())
            }

            Request::SetDefaultMinutes { minutes } => {
                if !(1..=MAX_DEFAULT_MINUTES).contains(&minutes) {
                    return Err(MobileError::invalid(format!(
                        "the widget's minutes must be between 1 and {MAX_DEFAULT_MINUTES}"
                    )));
                }
                let mut config = lestuds_store::config::Config::load(&self.home)?;
                config.widget_minutes = minutes;
                config.save(&self.home)?;
                Response::Ok(Done::default())
            }

            // files shared with the extensions
            Request::IngestCaptures => Response::Ingested(self.ingest_captures()?),
            Request::WidgetSnapshot { minutes } => {
                let (path, snapshot) = self.write_widget(minutes)?;
                Response::Widget {
                    path: path.display().to_string(),
                    snapshot: Box::new(snapshot),
                }
            }

            // lifecycle
            Request::SetActive { active } => {
                self.set_active(active);
                Response::Ok(Done::default())
            }

            // sync
            Request::Sync { request } => {
                let response = lestuds_desktop::sync::call(self.service.store(), &request)
                    .map_err(MobileError::Sync)?;
                if lestuds_desktop::sync::changes_data(&request) {
                    self.notify_changed();
                }
                Response::Sync { response }
            }
        })
    }

    fn undoable(&self, action: UndoAction, label: impl Into<String>) -> UndoInfo {
        let token = self
            .undo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(action);
        UndoInfo {
            token,
            label: label.into(),
        }
    }

    fn capture_link(
        &self,
        url: &str,
        medium: Option<lestuds_core::Medium>,
    ) -> Result<Done, MobileError> {
        let link = normalized_link(url).ok_or(DesktopError::NotAWebAddress)?;
        let done = self.create(NewEntry {
            id: ItemId::new(),
            link: Some(link),
            title: String::new(),
            notes: None,
            medium: medium.unwrap_or(lestuds_core::Medium::Article),
            est_minutes: None,
            section: None,
            content: None,
        })?;
        Ok(done)
    }

    fn add_entry(
        &self,
        title: String,
        medium: lestuds_core::Medium,
        lane: Option<&str>,
        minutes: Option<u32>,
        url: Option<&str>,
        notes: Option<String>,
    ) -> Result<Done, MobileError> {
        let link = match url.map(str::trim).filter(|url| !url.is_empty()) {
            Some(url) => Some(normalized_link(url).ok_or(DesktopError::NotAWebAddress)?),
            None => None,
        };
        let section = lane.map(section_id).transpose()?;
        if let Some(minutes) = minutes {
            if minutes == 0 || minutes > MAX_ESTIMATE_MINUTES {
                return Err(MobileError::invalid(ESTIMATE_HELP));
            }
        }
        self.create(NewEntry {
            id: ItemId::new(),
            link,
            title,
            notes,
            medium,
            est_minutes: minutes,
            section,
            content: None,
        })
    }

    /// Create one item and wake the worker so extraction starts at once.
    pub(crate) fn create(&self, entry: NewEntry) -> Result<Done, MobileError> {
        let id = entry.id;
        let outcome = self.service.create_entry(entry, Self::now())?;
        self.wake_worker();
        Ok(match outcome {
            InsertOutcome::Created => Done {
                id: Some(id.to_string()),
                duplicate: Some(false),
                changed: Some(true),
                ..Done::default()
            },
            InsertOutcome::Duplicate(existing) => Done {
                id: Some(existing.to_string()),
                duplicate: Some(true),
                message: Some("Already in your library".to_owned()),
                ..Done::default()
            },
        })
    }

    fn complete(&self, id: &str) -> Result<Done, MobileError> {
        let id = item_id(id)?;
        let now = Self::now();
        let prior = self.service.complete_returning_state(id, now)?;
        let undo = self.undoable(
            UndoAction::Complete {
                id,
                was_reading: prior == ItemState::Reading,
                finished_at: now,
            },
            "Marked done",
        );
        Ok(Done {
            id: Some(id.to_string()),
            undo: Some(undo),
            ..Done::default()
        })
    }

    fn snooze(
        &self,
        id: &str,
        until: Option<&str>,
        preset: Option<SnoozePreset>,
    ) -> Result<Done, MobileError> {
        let id = item_id(id)?;
        let now = Self::now();
        let (until, label) = match (until, preset) {
            (Some(text), _) => (parse_instant(text)?, "Snoozed"),
            (None, Some(SnoozePreset::LaterToday)) => {
                (now + Duration::hours(3), "Snoozed until later today")
            }
            (None, Some(SnoozePreset::NextWeek)) => {
                (now + Duration::days(7), "Snoozed until next week")
            }
            (None, Some(SnoozePreset::Tomorrow) | None) => {
                (now + DEFAULT_SNOOZE, "Snoozed until tomorrow")
            }
        };
        let previous = self.service.snooze_returning_previous(id, until, now)?;
        let undo = self.undoable(
            UndoAction::Snooze {
                id,
                previous,
                until,
            },
            label,
        );
        Ok(Done {
            id: Some(id.to_string()),
            undo: Some(undo),
            ..Done::default()
        })
    }

    fn undo(&self, token: &str) -> Result<Done, MobileError> {
        let action = self
            .undo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(token)
            .ok_or_else(|| MobileError::invalid("There is nothing to undo."))?;
        let now = Self::now();
        let count = match action {
            UndoAction::File { filed, .. } => self.service.undo_triage(&filed, now)?,
            UndoAction::Complete {
                id,
                was_reading,
                finished_at,
            } => {
                self.service
                    .undo_complete(id, was_reading, finished_at, now)?;
                1
            }
            UndoAction::Snooze {
                id,
                previous,
                until,
            } => {
                self.service.undo_snooze(id, previous, until, now)?;
                1
            }
            UndoAction::Delete { snapshot } => {
                self.service.restore_item(&snapshot)?;
                self.wake_worker();
                1
            }
        };
        Ok(Done {
            count: Some(count),
            ..Done::default()
        })
    }

    /// A lane given as an id names that lane; anything else is a name to find or create.
    fn lane_name(&self, lane: &str) -> Result<String, MobileError> {
        if let Ok(id) = lane.parse::<SectionId>() {
            let section = self
                .service
                .store()
                .get_section(id)?
                .ok_or_else(|| MobileError::invalid("That lane no longer exists."))?;
            return Ok(section.name);
        }
        Ok(lane.to_owned())
    }

    fn triage(
        &self,
        ids: &[String],
        lane: &str,
        minutes: Option<u32>,
    ) -> Result<Done, MobileError> {
        let ids: Vec<ItemId> = ids.iter().map(|id| item_id(id)).collect::<Result<_, _>>()?;
        let name = self.lane_name(lane)?;
        let now = Self::now();
        let (filed, section) = match ids.as_slice() {
            [one] => {
                let (filed, section) = self.service.triage_filed(*one, &name, minutes, now)?;
                (vec![filed], section)
            }
            many => self.service.triage_many_filed(many, &name, minutes, now)?,
        };
        let count = filed.len();
        let label = format!("Filed to {}", section.name);
        let undo = self.undoable(
            UndoAction::File {
                lane: section.name.clone(),
                filed,
            },
            label,
        );
        Ok(Done {
            id: ids.first().map(ToString::to_string).filter(|_| count == 1),
            lane_id: Some(section.id.to_string()),
            count: Some(count),
            message: Some(section.name),
            undo: Some(undo),
            ..Done::default()
        })
    }

    fn set_estimate(
        &self,
        id: &str,
        minutes: Option<u32>,
        text: Option<&str>,
    ) -> Result<Done, MobileError> {
        let id = item_id(id)?;
        let minutes = match (minutes, text.map(str::trim)) {
            (Some(minutes), _) => Some(minutes),
            (None, Some(text)) if !text.is_empty() => Some(
                parse_duration_minutes(text).ok_or_else(|| MobileError::invalid(ESTIMATE_HELP))?,
            ),
            (None, _) => None,
        };
        if minutes.is_some_and(|minutes| minutes == 0 || minutes > MAX_ESTIMATE_MINUTES) {
            return Err(MobileError::invalid(ESTIMATE_HELP));
        }
        let changed = self.service.set_estimate(id, minutes, Self::now())?;
        Ok(Done {
            id: Some(id.to_string()),
            changed: Some(changed),
            message: minutes.map(duration_label),
            ..Done::default()
        })
    }

    fn delete(&self, id: &str) -> Result<Done, MobileError> {
        let id = item_id(id)?;
        let snapshot = self.service.delete_item_snapshot(id)?;
        let undo = self.undoable(
            UndoAction::Delete {
                snapshot: Box::new(snapshot),
            },
            "Deleted",
        );
        Ok(Done {
            id: Some(id.to_string()),
            undo: Some(undo),
            ..Done::default()
        })
    }

    /// Move a queued item next to `before` or `after` by stepping it through the store's
    /// one-place move, which writes one fractional priority per step and refuses to cross
    /// from the known-estimate group into the unknown one.
    fn reorder(
        &self,
        id: &str,
        before: Option<&str>,
        after: Option<&str>,
    ) -> Result<Done, MobileError> {
        let (neighbour, after_it) = match (before, after) {
            (Some(neighbour), None) => (neighbour, false),
            (None, Some(neighbour)) => (neighbour, true),
            _ => return Err(MobileError::invalid("Give exactly one of before or after.")),
        };
        let (id, neighbour) = (item_id(id)?, item_id(neighbour)?);
        let item = self.service.item(id)?.ok_or(DesktopError::ItemNotFound)?;
        let lane = item
            .section_id
            .ok_or_else(|| MobileError::invalid("Only filed items can be reordered."))?;
        let order: Vec<ItemId> = self
            .service
            .store()
            .lane_items(lane)?
            .into_iter()
            .filter(|queued| queued.state == ItemState::Queued)
            .map(|queued| queued.id)
            .collect();
        let position = |wanted: ItemId| order.iter().position(|held| *held == wanted);
        let from = position(id).ok_or(DesktopError::OpenNotAllowed(item.state))?;
        let beside = position(neighbour)
            .ok_or_else(|| MobileError::invalid("That neighbour is not queued in this lane."))?;
        if from == beside {
            return Err(MobileError::invalid("An item cannot move next to itself."));
        }
        let target = match (after_it, from < beside) {
            (true, true) | (false, false) => beside,
            (true, false) => beside + 1,
            (false, true) => beside - 1,
        };
        let (direction, steps) = if target < from {
            (MoveDirection::Up, from - target)
        } else {
            (MoveDirection::Down, target - from)
        };
        let mut outcome = MoveOutcome::Moved;
        let mut moved = 0usize;
        for _ in 0..steps {
            outcome = self.service.move_item(id, direction)?;
            if outcome != MoveOutcome::Moved {
                break;
            }
            moved += 1;
        }
        Ok(Done {
            id: Some(id.to_string()),
            changed: Some(moved > 0),
            count: Some(moved),
            outcome: Some(
                match outcome {
                    MoveOutcome::Moved => "moved",
                    MoveOutcome::AtLaneEdge => "atLaneEdge",
                    MoveOutcome::EstimateGroupBoundary => "estimateGroupBoundary",
                }
                .to_owned(),
            ),
            ..Done::default()
        })
    }
}

impl Done {
    fn changed(id: ItemId) -> Self {
        Self::flag(id, true)
    }

    fn flag(id: ItemId, changed: bool) -> Self {
        Self {
            id: Some(id.to_string()),
            changed: Some(changed),
            ..Self::default()
        }
    }
}
