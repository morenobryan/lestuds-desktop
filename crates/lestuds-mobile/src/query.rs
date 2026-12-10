//! The read side: every query builds its payload from one consistent set of reads and
//! words it with the Mac's label functions.

use std::collections::HashMap;

use lestuds_core::{
    Item, ItemId, ItemState, Medium, Moment, Place, PlacePolicy, Section, SectionId,
};
use lestuds_desktop::app::view::{
    duration_label, extraction_status_line, extraction_word, footer_line, site_line, state_label,
    status_word, url_line, FINISHED_PROGRESS,
};
use lestuds_desktop::bench_layout::{board_status, fit_line, moment_sentence};
use lestuds_desktop::library::{rows as library_rows, status_label, LibraryStatus};
use lestuds_desktop::theme::{lane_colour, READER_LINE_HEIGHT_FACTOR};
use lestuds_desktop::{BenchSnapshot, ExtractionView, SEARCH_LIMIT};
use lestuds_store::config::{Config, ReaderFontSize, ReaderLineWidth};
use lestuds_store::{HIT_END, HIT_START};

use crate::dto::{
    BenchCounts, BenchRow, BenchView, DetailActions, Extraction, FooterAction, InboxView,
    ItemDetail, ItemRow, KindOption, LaneChip, LaneCounts, LaneInfo, LaneItemsView, LibraryView,
    MetadataLine, MinutesOption, MomentView, PlaceOption, PlacePolicyView, ReaderOption,
    ReaderSettings, ReaderView, SearchResult, SearchView, SettingsView, SnippetPart, SnoozeOption,
};
use crate::error::MobileError;
use crate::labels::{
    can_read, default_minutes_options, estimate_presets, item_id, kind, length, needs_link,
    place_label, progress_label, rfc3339, section_id,
};
use crate::protocol::{PlaceArg, SnoozePreset, StatusArg};
use crate::MobileCore;

/// The lanes in display order, for names and colour slots.
pub struct LaneBook {
    sections: Vec<Section>,
}

impl LaneBook {
    pub const fn new(sections: Vec<Section>) -> Self {
        Self { sections }
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    fn entry(&self, id: SectionId) -> Option<(usize, &Section)> {
        self.sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.id == id)
    }

    pub fn name(&self, id: Option<SectionId>) -> Option<String> {
        self.entry(id?).map(|(_, section)| section.name.clone())
    }

    pub fn colour(&self, id: Option<SectionId>) -> Option<u8> {
        self.entry(id?)
            .map(|(position, section)| lane_colour(section, position))
    }

    pub fn info(&self, position: usize, counts: LaneCounts) -> Option<LaneInfo> {
        let section = self.sections.get(position)?;
        Some(LaneInfo {
            id: section.id.to_string(),
            name: section.name.clone(),
            colour: section.colour,
            colour_slot: lane_colour(section, position),
            is_focus: section.is_focus,
            position,
            counts,
            count_label: count_label(counts.live),
        })
    }
}

fn count_label(live: usize) -> String {
    match live {
        0 => "Empty".to_owned(),
        1 => "1 item".to_owned(),
        many => format!("{many} items"),
    }
}

const fn extraction(view: ExtractionView) -> Extraction {
    Extraction {
        status: view.status,
        retrying: view.retrying,
    }
}

/// One list row for `item`.
pub fn item_row(item: &Item, lanes: &LaneBook, view: ExtractionView) -> ItemRow {
    ItemRow {
        id: item.id.to_string(),
        title: item.title.clone(),
        medium: item.medium,
        kind: kind(item.medium),
        state: item.state,
        state_label: status_label(item.state).to_owned(),
        lane: lanes.name(item.section_id),
        lane_id: item.section_id.map(|id| id.to_string()),
        lane_colour: lanes.colour(item.section_id),
        est_minutes: item.est_minutes,
        length: length(item.est_minutes),
        progress: item.progress,
        progress_label: progress_label(item.progress),
        position_hint: item.position_hint.clone(),
        snoozed_until: item.snoozed_until.map(rfc3339),
        extraction: extraction(view),
        extraction_line: item
            .url
            .is_some()
            .then(|| extraction_status_line(Some((view.status, view.retrying))))
            .flatten()
            .map(str::to_owned),
        has_link: item.url.is_some(),
        can_read: can_read(item.medium, item.state),
        url: item.url.clone(),
        url_line: url_line(item.url.as_deref()),
        site_line: site_line(item),
    }
}

impl MobileCore {
    pub(crate) fn lane_book(&self) -> Result<LaneBook, MobileError> {
        Ok(LaneBook::new(self.service.sections()?))
    }

    fn rows_for(&self, items: &[Item], lanes: &LaneBook) -> Result<Vec<ItemRow>, MobileError> {
        let views = self.service.extraction_views(items)?;
        Ok(items
            .iter()
            .map(|item| {
                let view = views.get(&item.id).copied().unwrap_or(ExtractionView {
                    status: item.extraction_status,
                    retrying: false,
                });
                item_row(item, lanes, view)
            })
            .collect())
    }

    fn inbox_count(&self) -> Result<usize, MobileError> {
        Ok(self.service.inbox()?.len())
    }

    // ---- bench ----

    pub(crate) fn bench(
        &self,
        minutes: Option<u32>,
        place: PlaceArg,
        lane: Option<&str>,
    ) -> Result<BenchView, MobileError> {
        let section = lane.map(section_id).transpose()?;
        let moment = Moment {
            minutes,
            place: place.into(),
            section,
        };
        let snapshot = self.service.bench(&moment, Self::now())?;
        let lanes = self.lane_book()?;
        let mut view = bench_view(&snapshot, &moment, &lanes);
        view.inbox_count = self.inbox_count()?;
        Ok(view)
    }

    // ---- lanes ----

    fn lane_counts(&self, lanes: &LaneBook) -> Result<Vec<LaneInfo>, MobileError> {
        let mut counts: HashMap<SectionId, LaneCounts> = HashMap::new();
        for item in self.service.library()? {
            let Some(lane) = item.section_id else {
                continue;
            };
            let entry = counts.entry(lane).or_default();
            match item.state {
                ItemState::Queued => {
                    entry.queued += 1;
                    entry.live += 1;
                }
                ItemState::Reading => {
                    entry.reading += 1;
                    entry.live += 1;
                }
                ItemState::Done => entry.done += 1,
                _ => {}
            }
        }
        Ok((0..lanes.sections().len())
            .filter_map(|position| {
                let id = lanes.sections().get(position)?.id;
                lanes.info(position, counts.get(&id).copied().unwrap_or_default())
            })
            .collect())
    }

    pub(crate) fn lanes_view(&self) -> Result<(Vec<LaneInfo>, usize), MobileError> {
        let lanes = self.lane_book()?;
        Ok((self.lane_counts(&lanes)?, self.inbox_count()?))
    }

    pub(crate) fn lane_items(&self, lane: &str) -> Result<LaneItemsView, MobileError> {
        let id = section_id(lane)?;
        let lanes = self.lane_book()?;
        let info = self
            .lane_counts(&lanes)?
            .into_iter()
            .find(|info| info.id == id.to_string())
            .ok_or_else(|| MobileError::invalid("lane not found"))?;
        let items = self.service.store().lane_items(id)?;
        Ok(LaneItemsView {
            lane: info,
            items: self.rows_for(&items, &lanes)?,
        })
    }

    // ---- inbox and library ----

    pub(crate) fn inbox_view(&self) -> Result<InboxView, MobileError> {
        let lanes = self.lane_book()?;
        let items = self.service.inbox()?;
        let rows = self.rows_for(&items, &lanes)?;
        let count = rows.len();
        Ok(InboxView {
            count,
            count_line: (count > 0).then(|| format!("{count} to file")),
            lanes: self.lane_counts(&lanes)?,
            estimate_presets: estimate_presets(),
            empty_message: rows
                .is_empty()
                .then(|| "Inbox zero. Saved links land here.".to_owned()),
            items: rows,
        })
    }

    pub(crate) fn library_view(
        &self,
        status: StatusArg,
        lane: Option<&str>,
    ) -> Result<LibraryView, MobileError> {
        let lane = lane.map(section_id).transpose()?;
        let lanes = self.lane_book()?;
        let all = self.service.library()?;
        let status = match status {
            StatusArg::Active => LibraryStatus::Active,
            StatusArg::Done => LibraryStatus::Done,
            StatusArg::All => LibraryStatus::All,
        };
        let picked: Vec<Item> = library_rows(&all, lanes.sections(), status, lane)
            .into_iter()
            .cloned()
            .collect();
        let rows = self.rows_for(&picked, &lanes)?;
        Ok(LibraryView {
            count_line: match rows.len() {
                0 => None,
                1 => Some("1 item".to_owned()),
                many => Some(format!("{many} items")),
            },
            empty_message: rows.is_empty().then(|| {
                if all.is_empty() {
                    "Your Library is empty. File items from the Inbox and they appear here."
                } else {
                    "Nothing matches these filters."
                }
                .to_owned()
            }),
            items: rows,
        })
    }

    // ---- item ----

    pub(crate) fn item_detail(&self, id: &str) -> Result<ItemDetail, MobileError> {
        let id = item_id(id)?;
        let snapshot = self.service.detail(id)?;
        let item = snapshot.item;
        let lanes = self.lane_book()?;
        let view = self.service.extraction_view(id)?;
        let row = item_row(&item, &lanes, view);
        let medium_word = kind(item.medium);
        let editable = !matches!(item.state, ItemState::Done | ItemState::Archived);
        let live = matches!(item.state, ItemState::Queued | ItemState::Reading);
        let consumed = matches!(item.medium, Medium::Video | Medium::Paper | Medium::Podcast);
        let page = item.total_pages.map(|total| {
            let page = (item.progress * f64::from(total)).round();
            // A share of a page count: non-negative and within `total`.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let page = page.clamp(0.0, f64::from(total)) as u32;
            page
        });
        let progress_caption = match item.medium {
            Medium::Book => {
                let read = format!("{:.0}% read", item.progress * 100.0);
                Some(item.total_pages.map_or_else(
                    || format!("{read} · page count not set"),
                    |total| format!("{read} · total {total} pages"),
                ))
            }
            Medium::Course => Some(format!("{:.0}% complete", item.progress * 100.0)),
            _ => None,
        };
        Ok(ItemDetail {
            meta_line: item.est_minutes.map_or_else(
                || medium_word.clone(),
                |minutes| format!("{medium_word} · {}", duration_label(minutes)),
            ),
            byline: item.byline.clone(),
            site: item.site.clone(),
            notes: item.notes.clone(),
            total_pages: item.total_pages,
            page,
            added_at: rfc3339(item.added_at),
            metadata: vec![
                MetadataLine {
                    label: "Lane".to_owned(),
                    value: snapshot.section_name.unwrap_or_else(|| "—".to_owned()),
                    colour: row.lane_colour,
                },
                plain("Status", state_label(item.state)),
                plain("Estimate", &length(item.est_minutes)),
                plain("Progress", &format!("{:.0}%", item.progress * 100.0)),
            ],
            actions: DetailActions {
                open_reader: can_read(item.medium, item.state),
                open_original: item.url.is_some(),
                complete: live,
                snooze: live,
                triage: item.state == ItemState::Inbox,
                back_to_inbox: matches!(item.state, ItemState::Done | ItemState::Archived),
                move_to_lane: matches!(item.state, ItemState::Queued | ItemState::Reading),
                edit_notes: editable,
                edit_position: editable && consumed,
                edit_pages: item.medium == Medium::Book && item.state != ItemState::Archived,
                edit_course_progress: item.medium == Medium::Course && live,
                mark_consumed: consumed && live,
                mark_consumed_label: match item.medium {
                    Medium::Video => "Mark watched",
                    Medium::Podcast => "Mark listened",
                    _ => "Mark read",
                }
                .to_owned(),
                retry_extraction: item.state == ItemState::Inbox
                    && item.url.is_some()
                    && (view.retrying || view.status == lestuds_core::ExtractionStatus::Failed),
            },
            progress_caption,
            row,
        })
    }

    // ---- reader ----

    pub(crate) fn reader_view(&self, id: &str) -> Result<ReaderView, MobileError> {
        let id = item_id(id)?;
        let snapshot = self.service.open_article(id, Self::now())?;
        let lanes = self.lane_book()?;
        let item = &snapshot.item;
        let mut meta = vec![kind(item.medium)];
        meta.extend(item.est_minutes.map(duration_label));
        meta.extend(progress_label(item.progress).map(|label| format!("{label} read")));
        let has_content = snapshot.has_content;
        let empty = snapshot.document.is_empty();
        let pending = self.service.extraction_view(id)?;
        let empty_message = empty.then(|| {
            extraction_status_line(Some((pending.status, pending.retrying))).map_or_else(
                || "There is no stored text for this article.".to_owned(),
                |line| format!("{line}…"),
            )
        });
        Ok(ReaderView {
            id: item.id.to_string(),
            title: item.title.clone(),
            meta_line: meta.join(" · "),
            lane: lanes.name(item.section_id),
            lane_colour: lanes.colour(item.section_id),
            url: item.url.clone(),
            state: item.state,
            restore_fraction: snapshot.progress,
            has_content,
            end_line: (has_content && !empty).then(|| "End of article".to_owned()),
            empty_message,
            blocks: snapshot.document.blocks,
            settings: reader_settings(&self.config()),
        })
    }

    // ---- search ----

    pub(crate) fn search_view(
        &self,
        query: &str,
        limit: Option<u32>,
    ) -> Result<SearchView, MobileError> {
        let lanes = self.lane_book()?;
        let rows = self
            .service
            .search(query, limit.unwrap_or(SEARCH_LIMIT).min(100))?;
        Ok(SearchView {
            query: query.to_owned(),
            results: rows
                .into_iter()
                .map(|row| SearchResult {
                    id: row.item_id.to_string(),
                    title: row.title,
                    medium: row.medium,
                    kind: kind(row.medium),
                    state: row.state,
                    state_label: status_label(row.state).to_owned(),
                    lane: row.section,
                    lane_id: row.section_id.map(|id| id.to_string()),
                    lane_colour: lanes.colour(row.section_id),
                    est_minutes: row.est_minutes,
                    length: length(row.est_minutes),
                    can_read: can_read(row.medium, row.state),
                    snippet_plain: lestuds_store::bracket_snippet(&row.snippet),
                    snippet: snippet_parts(&row.snippet),
                    score: row.score,
                })
                .collect(),
        })
    }

    // ---- settings ----

    /// The stored configuration, or the defaults when the file is unreadable.
    pub(crate) fn config(&self) -> Config {
        Config::load(&self.home).unwrap_or_default()
    }

    pub(crate) fn settings_view(&self) -> SettingsView {
        let config = self.config();
        let policy = PlacePolicy::default();
        let kinds = [
            Medium::Article,
            Medium::Paper,
            Medium::Video,
            Medium::Book,
            Medium::Project,
            Medium::Course,
            Medium::Podcast,
        ];
        SettingsView {
            places: [Place::Desk, Place::Phone, Place::Bed]
                .into_iter()
                .map(|place| PlacePolicyView {
                    place: place.into(),
                    label: place_label(place).to_owned(),
                    kinds: kinds
                        .into_iter()
                        .filter(|&medium| policy.allows(medium, place))
                        .collect(),
                })
                .collect(),
            kinds: kinds
                .into_iter()
                .map(|medium| KindOption {
                    medium,
                    label: kind(medium),
                    needs_link: needs_link(medium),
                })
                .collect(),
            reader: reader_settings(&config),
            font_options: ReaderFontSize::ALL
                .into_iter()
                .map(|size| ReaderOption {
                    value: match size {
                        ReaderFontSize::Small => "s",
                        ReaderFontSize::Medium => "m",
                        ReaderFontSize::Large => "l",
                    }
                    .to_owned(),
                    label: size.label().to_owned(),
                })
                .collect(),
            width_options: ReaderLineWidth::ALL
                .into_iter()
                .map(|width| ReaderOption {
                    value: match width {
                        ReaderLineWidth::Narrow => "narrow",
                        ReaderLineWidth::Medium => "medium",
                        ReaderLineWidth::Wide => "wide",
                    }
                    .to_owned(),
                    label: width.label().to_owned(),
                })
                .collect(),
            estimate_presets: estimate_presets(),
            snooze_options: [
                (SnoozePreset::LaterToday, "Later today"),
                (SnoozePreset::Tomorrow, "Tomorrow"),
                (SnoozePreset::NextWeek, "Next week"),
            ]
            .into_iter()
            .map(|(preset, label)| SnoozeOption {
                preset,
                label: label.to_owned(),
            })
            .collect(),
            lane_colour_slots: (0..8).collect(),
            default_minutes: config.widget_minutes,
            default_minutes_options: default_minutes_options(),
            auto_file_captures: config.auto_file_captures,
        }
    }
}

fn plain(label: &str, value: &str) -> MetadataLine {
    MetadataLine {
        label: label.to_owned(),
        value: value.to_owned(),
        colour: None,
    }
}

pub const fn reader_settings(config: &Config) -> ReaderSettings {
    ReaderSettings {
        font_size: config.reader_font_size,
        font_points: config.reader_font_size.points(),
        line_width: config.reader_line_width,
        column_points: config.reader_line_width.points(),
        line_height_factor: READER_LINE_HEIGHT_FACTOR,
    }
}

/// Split a store snippet at its private-use match markers.
fn snippet_parts(snippet: &str) -> Vec<SnippetPart> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut hit = false;
    for c in snippet.chars() {
        let boundary = match c {
            HIT_START => Some(true),
            HIT_END => Some(false),
            _ => None,
        };
        match boundary {
            Some(next) => {
                if !text.is_empty() {
                    parts.push(SnippetPart {
                        text: std::mem::take(&mut text),
                        hit,
                    });
                }
                hit = next;
            }
            None => text.push(c),
        }
    }
    if !text.is_empty() {
        parts.push(SnippetPart { text, hit });
    }
    parts
}

fn lane_chips(
    lanes: &LaneBook,
    moment: &Moment,
    ranked_lanes: &[Option<SectionId>],
) -> Vec<LaneChip> {
    lanes
        .sections()
        .iter()
        .enumerate()
        .map(|(position, section)| LaneChip {
            id: section.id.to_string(),
            name: section.name.clone(),
            colour_slot: lane_colour(section, position),
            is_focus: section.is_focus,
            count: ranked_lanes
                .iter()
                .filter(|lane| **lane == Some(section.id))
                .count(),
            chosen: moment.section == Some(section.id),
        })
        .collect()
}

fn minutes_options(current: Option<u32>) -> Vec<MinutesOption> {
    [(5, "5"), (15, "15"), (30, "30")]
        .into_iter()
        .map(|(minutes, label)| MinutesOption {
            label: label.to_owned(),
            minutes: Some(minutes),
            active: current == Some(minutes),
        })
        .chain(std::iter::once(MinutesOption {
            label: "60+".to_owned(),
            minutes: None,
            active: current.is_none(),
        }))
        .collect()
}

fn place_options(current: Place) -> Vec<PlaceOption> {
    [Place::Desk, Place::Phone, Place::Bed]
        .into_iter()
        .map(|option| PlaceOption {
            label: place_label(option).to_owned(),
            place: option.into(),
            active: option == current,
        })
        .collect()
}

struct RowContext<'a> {
    snapshot: &'a BenchSnapshot,
    moment: &'a Moment,
    lanes: &'a LaneBook,
    focused: Option<SectionId>,
}

impl RowContext<'_> {
    fn row(&self, id: ItemId, index: usize, later: bool) -> Option<BenchRow> {
        let (snapshot, moment, lanes, focused) =
            (self.snapshot, self.moment, self.lanes, self.focused);
        let row = snapshot.row(id)?;
        let boarding = index == 0 && !later;
        let status = board_status(index, later);
        let fit = (!later)
            .then(|| fit_line(moment.minutes, row.est_minutes))
            .flatten();
        let word = extraction_word(row).filter(|_| row.has_link);
        let mut sub: Vec<String> = fit.clone().into_iter().collect();
        if row.state == ItemState::Reading {
            sub.push(status_word(row.state).to_owned());
        }
        sub.extend(word.map(str::to_owned));
        Some(BenchRow {
            id: id.to_string(),
            title: row.title.clone(),
            medium: row.medium,
            kind: kind(row.medium),
            state: row.state,
            state_label: status_label(row.state).to_owned(),
            lane: lanes.name(row.section_id),
            lane_id: row.section_id.map(|lane| lane.to_string()),
            lane_colour: lanes.colour(row.section_id),
            in_focus: focused.is_some() && row.section_id == focused,
            est_minutes: row.est_minutes,
            length: length(row.est_minutes),
            progress: row.progress,
            progress_label: progress_label(row.progress),
            position_hint: row.position_hint.clone(),
            extraction: extraction(row.extraction),
            extraction_word: word.map(str::to_owned),
            has_link: row.has_link,
            url: row.url.clone(),
            status,
            status_label: status.label().to_owned(),
            fit,
            sub: (!sub.is_empty()).then(|| sub.join(" · ")),
            boarding,
            almost_done: row.state == ItemState::Reading && row.progress >= FINISHED_PROGRESS,
            can_read: can_read(row.medium, row.state),
        })
    }
}

/// The bench payload from a composed snapshot.
pub fn bench_view(snapshot: &BenchSnapshot, moment: &Moment, lanes: &LaneBook) -> BenchView {
    let focused = lanes
        .sections()
        .iter()
        .find(|section| section.is_focus)
        .map(|section| section.id);
    let ranked_lanes: Vec<Option<SectionId>> = snapshot
        .bench
        .board()
        .filter_map(|entry| snapshot.row(entry.item_id).map(|row| row.section_id))
        .collect();
    let ctx = RowContext {
        snapshot,
        moment,
        lanes,
        focused,
    };
    let make = |id: ItemId, index: usize, later: bool| ctx.row(id, index, later);
    let rows: Vec<BenchRow> = snapshot
        .bench
        .entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| make(entry.item_id, index, false))
        .collect();
    let later: Vec<BenchRow> = snapshot
        .bench
        .later
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| make(entry.item_id, rows.len() + index, true))
        .collect();
    let sentence = moment_sentence(moment.minutes, moment.place);
    let place: PlaceArg = moment.place.into();
    let chips = lane_chips(lanes, moment, &ranked_lanes);
    let counts = BenchCounts {
        excluded_by_place: snapshot.bench.excluded_by_place,
        snoozed: snapshot.bench.snoozed,
    };
    let empty = rows.is_empty() && later.is_empty();
    BenchView {
        moment: MomentView {
            minutes: moment.minutes,
            place,
            lane: moment.section.map(|lane| lane.to_string()),
        },
        sentence: format!("{}{}", sentence.lead, sentence.place),
        sentence_lead: sentence.lead,
        sentence_place: sentence.place.to_owned(),
        later_label: moment.minutes.map_or_else(
            || "LONGER".to_owned(),
            |minutes| format!("LONGER THAN {minutes} MIN"),
        ),
        minutes_options: minutes_options(moment.minutes),
        place_options: place_options(moment.place),
        footer: footer_line(counts.excluded_by_place, counts.snoozed, snapshot.place),
        footer_action: (counts.excluded_by_place > 0)
            .then_some(snapshot.better_place)
            .flatten()
            .filter(|better| *better != moment.place)
            .map(|better| FooterAction {
                label: format!("Show on {}", place_label(better)),
                place: better.into(),
            }),
        counts,
        empty_message: if empty {
            Some("Nothing matches this moment. Try a longer break or another place.".to_owned())
        } else if rows.is_empty() {
            moment
                .minutes
                .map(|minutes| format!("Nothing fits {minutes} minutes. These need longer:"))
        } else {
            None
        },
        lanes: chips,
        rows,
        later,
        inbox_count: 0,
    }
}
