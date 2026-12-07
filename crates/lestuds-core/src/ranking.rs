//! Bench eligibility and composition: decide what to do now given time, place
//! and lane.
//!
//! This module is the rulebook for the bench. It answers, in pure logic, which
//! items are eligible right now and in what order they should be shown, without
//! touching the clock, the store or any IO.

use std::cmp::Ordering;
use std::collections::VecDeque;

use time::OffsetDateTime;
use uuid::Uuid;

use crate::id::{ItemId, SectionId};
use crate::item::{Item, ItemState, Medium};
use crate::section::Section;

/// Where the user is consuming from right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// At a desk.
    Desk,
    /// On a phone.
    Phone,
    /// In bed.
    Bed,
}

/// The consumption context: how much time, where, and which lane to focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// Minutes available; `None` means 60+ (unbounded).
    pub minutes: Option<u32>,
    /// Where the user is.
    pub place: Place,
    /// An optional lane filter; `None` composes across all lanes.
    pub section: Option<SectionId>,
}

/// The set of places a single medium can be consumed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Places {
    desk: bool,
    phone: bool,
    bed: bool,
}

/// The policy mapping each medium to the places it fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacePolicy {
    article: Places,
    paper: Places,
    video: Places,
    book: Places,
    project: Places,
}

impl Default for PlacePolicy {
    fn default() -> Self {
        Self {
            article: Places {
                desk: true,
                phone: true,
                bed: false,
            },
            paper: Places {
                desk: true,
                phone: false,
                bed: false,
            },
            video: Places {
                desk: true,
                phone: false,
                bed: false,
            },
            book: Places {
                desk: false,
                phone: true,
                bed: true,
            },
            project: Places {
                desk: true,
                phone: false,
                bed: false,
            },
        }
    }
}

impl PlacePolicy {
    /// Whether `medium` can be consumed at `place`.
    #[must_use]
    pub const fn allows(&self, medium: Medium, place: Place) -> bool {
        let places = match medium {
            Medium::Article => self.article,
            Medium::Paper => self.paper,
            Medium::Video => self.video,
            Medium::Book => self.book,
            Medium::Project => self.project,
        };
        match place {
            Place::Desk => places.desk,
            Place::Phone => places.phone,
            Place::Bed => places.bed,
        }
    }
}

/// Whether `medium` can be consumed at `place` under the default policy.
#[must_use]
pub fn medium_fits_place(medium: Medium, place: Place) -> bool {
    PlacePolicy::default().allows(medium, place)
}

/// Why an item was ranked into the bench.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RankReason {
    /// Currently being read; pinned to the top of its lane.
    Reading,
    /// Queued with a known time estimate that fits the moment.
    KnownFit,
    /// Queued with no time estimate.
    UnknownEstimate,
}

/// A single slot in the composed bench.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BenchEntry {
    /// The item to consume.
    pub item_id: ItemId,
    /// The lane the item belongs to.
    pub section_id: SectionId,
    /// Why it was chosen.
    pub reason: RankReason,
}

/// The composed bench plus aggregate exclusion counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bench {
    /// Up to five items in display order.
    pub entries: Vec<BenchEntry>,
    /// Items that fit every other condition but not the current place.
    pub excluded_by_place: usize,
    /// Items excluded because they are still snoozed.
    pub snoozed: usize,
    /// Up to three items that pass every condition except the time budget, ranked as
    /// `entries` are. Never in `entries`; always empty while the budget is open. An
    /// over-long item at the wrong place appears here and in `excluded_by_place` in
    /// neither case, and a snoozed one counts only as snoozed.
    pub later: Vec<BenchEntry>,
}

impl Bench {
    /// Every entry in board order: the fitting entries, then the later ones.
    pub fn board(&self) -> impl Iterator<Item = &BenchEntry> {
        self.entries.iter().chain(self.later.iter())
    }
}

/// How many "later" items the bench shows.
const LATER_LIMIT: usize = 3;
/// How many fitting items the bench shows.
const ENTRY_LIMIT: usize = 5;

/// Whether an item is eligible for the given moment, right now.
#[must_use]
pub fn is_eligible(
    item: &Item,
    moment: &Moment,
    now: OffsetDateTime,
    policy: &PlacePolicy,
) -> bool {
    classify(item, moment, now, policy) == Eligibility::Eligible
}

/// The classified eligibility of an item, driving both the bool check and the
/// exclusion counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Eligibility {
    Eligible,
    Snoozed,
    WrongPlace,
    /// Passes everything except the time budget.
    TooLong,
    Ineligible,
}

fn classify(
    item: &Item,
    moment: &Moment,
    now: OffsetDateTime,
    policy: &PlacePolicy,
) -> Eligibility {
    if !matches!(item.state, ItemState::Queued | ItemState::Reading) {
        return Eligibility::Ineligible;
    }
    if item.snoozed_until.is_some_and(|t| t > now) {
        return Eligibility::Snoozed;
    }
    let fits = time_fits(item.est_minutes, moment.minutes);
    let place_ok = policy.allows(item.medium, moment.place);
    match (fits, place_ok) {
        (true, true) => Eligibility::Eligible,
        (true, false) => Eligibility::WrongPlace,
        (false, true) => Eligibility::TooLong,
        (false, false) => Eligibility::Ineligible,
    }
}

/// Progress at which an item counts as finished for ranking.
pub const FINISHED_PROGRESS: f64 = 0.95;

/// Whether the reader has got (nearly) to the end of the item.
#[must_use]
pub fn is_finished(item: &Item) -> bool {
    item.progress >= FINISHED_PROGRESS
}

const fn time_fits(est_minutes: Option<u32>, available: Option<u32>) -> bool {
    match (available, est_minutes) {
        (Some(available), Some(est)) => est <= available,
        _ => true,
    }
}

/// Compose the bench for the given moment.
#[must_use]
pub fn compose(
    items: &[Item],
    sections: &[Section],
    moment: &Moment,
    now: OffsetDateTime,
    policy: &PlacePolicy,
) -> Bench {
    let mut excluded_by_place = 0usize;
    let mut snoozed = 0usize;
    let mut eligible: Vec<&Item> = Vec::new();
    let mut too_long: Vec<&Item> = Vec::new();

    for item in items {
        match classify(item, moment, now, policy) {
            Eligibility::Snoozed => snoozed += 1,
            Eligibility::WrongPlace => excluded_by_place += 1,
            Eligibility::Eligible => eligible.push(item),
            Eligibility::TooLong => too_long.push(item),
            Eligibility::Ineligible => {}
        }
    }

    let rank_pool = |pool: &[&Item], limit: usize| {
        moment.section.map_or_else(
            || compose_unfiltered(pool, sections, limit),
            |section| compose_filtered(pool, section, limit),
        )
    };
    // Finished items (nearly all read) trail the unfinished ones; each group keeps the
    // lane-quota ranking among itself.
    let rank = |pool: &[&Item], limit: usize| {
        let (done, open): (Vec<&Item>, Vec<&Item>) =
            pool.iter().copied().partition(|item| is_finished(item));
        let mut entries = rank_pool(&open, limit);
        let room = limit.saturating_sub(entries.len());
        if room > 0 {
            entries.extend(rank_pool(&done, room));
        }
        entries
    };
    let entries = rank(&eligible, ENTRY_LIMIT);
    let later = rank(&too_long, LATER_LIMIT);

    Bench {
        entries,
        excluded_by_place,
        snoozed,
        later,
    }
}

/// A lane entry before its section is attached.
#[derive(Debug, Clone, Copy)]
struct LaneEntry {
    item_id: ItemId,
    reason: RankReason,
}

fn compose_filtered(eligible: &[&Item], section: SectionId, limit: usize) -> Vec<BenchEntry> {
    let lane_items: Vec<&Item> = eligible
        .iter()
        .copied()
        .filter(|item| item.section_id == Some(section))
        .collect();
    order_lane(&lane_items)
        .into_iter()
        .take(limit)
        .map(|entry| BenchEntry {
            item_id: entry.item_id,
            section_id: section,
            reason: entry.reason,
        })
        .collect()
}

fn compose_unfiltered(eligible: &[&Item], sections: &[Section], limit: usize) -> Vec<BenchEntry> {
    let ordered = ordered_sections(sections);
    let has_focus = ordered.first().is_some_and(|section| section.is_focus);

    let mut lanes: Vec<(SectionId, VecDeque<LaneEntry>)> = ordered
        .iter()
        .map(|section| {
            let lane_items: Vec<&Item> = eligible
                .iter()
                .copied()
                .filter(|item| item.section_id == Some(section.id))
                .collect();
            (section.id, VecDeque::from(order_lane(&lane_items)))
        })
        .collect();

    let mut result: Vec<BenchEntry> = Vec::with_capacity(limit);

    // First pass: the focus lane (if any) gets up to two slots, every other
    // lane gets up to one.
    for (i, (section_id, lane)) in lanes.iter_mut().enumerate() {
        let quota = if i == 0 && has_focus { 2 } else { 1 };
        for _ in 0..quota {
            if result.len() >= limit {
                break;
            }
            if let Some(entry) = lane.pop_front() {
                result.push(BenchEntry {
                    item_id: entry.item_id,
                    section_id: *section_id,
                    reason: entry.reason,
                });
            }
        }
    }

    // Subsequent passes: round-robin, one slot per lane per pass.
    loop {
        if result.len() >= limit {
            break;
        }
        let before = result.len();
        for (section_id, lane) in &mut lanes {
            if result.len() >= limit {
                break;
            }
            if let Some(entry) = lane.pop_front() {
                result.push(BenchEntry {
                    item_id: entry.item_id,
                    section_id: *section_id,
                    reason: entry.reason,
                });
            }
        }
        if result.len() == before {
            break;
        }
    }

    result
}

fn ordered_sections(sections: &[Section]) -> Vec<&Section> {
    let mut focus: Vec<&Section> = sections.iter().filter(|section| section.is_focus).collect();
    focus.sort_by(|a, b| section_order(a, b));

    let chosen = focus.first().copied();

    let mut others: Vec<&Section> = sections
        .iter()
        .filter(|section| chosen.is_none_or(|focus| focus.id != section.id))
        .collect();
    others.sort_by(|a, b| section_order(a, b));

    let mut ordered = Vec::with_capacity(sections.len());
    if let Some(focus) = chosen {
        ordered.push(focus);
    }
    ordered.extend(others);
    ordered
}

fn order_lane(items: &[&Item]) -> Vec<LaneEntry> {
    let mut reading: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|item| item.state == ItemState::Reading)
        .collect();
    let mut known: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|item| item.state == ItemState::Queued && item.est_minutes.is_some())
        .collect();
    let mut unknown: Vec<&Item> = items
        .iter()
        .copied()
        .filter(|item| item.state == ItemState::Queued && item.est_minutes.is_none())
        .collect();

    reading.sort_by(|a, b| reading_order(a, b));
    known.sort_by(|a, b| priority_order(a, b));
    unknown.sort_by(|a, b| priority_order(a, b));

    let mut out = Vec::with_capacity(items.len());
    out.extend(reading.into_iter().map(|item| LaneEntry {
        item_id: item.id,
        reason: RankReason::Reading,
    }));
    out.extend(known.into_iter().map(|item| LaneEntry {
        item_id: item.id,
        reason: RankReason::KnownFit,
    }));
    out.extend(unknown.into_iter().map(|item| LaneEntry {
        item_id: item.id,
        reason: RankReason::UnknownEstimate,
    }));
    out
}

fn reading_order(a: &Item, b: &Item) -> Ordering {
    match (a.last_opened_at, b.last_opened_at) {
        (Some(x), Some(y)) => y
            .cmp(&x)
            .then_with(|| uuid_order(Uuid::from(a.id), Uuid::from(b.id))),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => uuid_order(Uuid::from(a.id), Uuid::from(b.id)),
    }
}

fn priority_order(a: &Item, b: &Item) -> Ordering {
    a.priority
        .partial_cmp(&b.priority)
        .unwrap_or(Ordering::Equal)
        .then_with(|| uuid_order(Uuid::from(a.id), Uuid::from(b.id)))
}

fn section_order(a: &Section, b: &Section) -> Ordering {
    a.position
        .cmp(&b.position)
        .then_with(|| uuid_order(Uuid::from(a.id), Uuid::from(b.id)))
}

fn uuid_order(a: Uuid, b: Uuid) -> Ordering {
    a.cmp(&b)
}
