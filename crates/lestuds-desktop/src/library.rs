//! The Library screen's filters and ordering: every queued, reading or done item,
//! regardless of the moment's place and time budget.
//!
//! The controller keeps the last refresh's items and applies these in memory, so
//! nothing here touches the store.

use lestuds_core::{Item, ItemState, Section, SectionId};
use serde::{Deserialize, Serialize};

/// Which lifecycle states the Library lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryStatus {
    /// Queued and reading items.
    #[default]
    Active,
    /// Finished items.
    Done,
    /// Queued, reading and done items.
    All,
}

impl LibraryStatus {
    /// The wire spelling, as a status segment carries it.
    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Done => "done",
            Self::All => "all",
        }
    }

    /// Whether an item in `state` is listed under this status. Inbox and archived items
    /// never are.
    #[must_use]
    pub const fn includes(self, state: ItemState) -> bool {
        matches!(
            (self, state),
            (
                Self::Active | Self::All,
                ItemState::Queued | ItemState::Reading
            ) | (Self::Done | Self::All, ItemState::Done)
        )
    }
}

/// The status column's word for an item: `Queued`, `In progress` or `Done`.
#[must_use]
pub const fn status_label(state: ItemState) -> &'static str {
    match state {
        ItemState::Queued => "Queued",
        ItemState::Reading => "In progress",
        ItemState::Done => "Done",
        ItemState::Inbox => "Inbox",
        ItemState::Archived => "Archived",
    }
}

const fn state_rank(state: ItemState) -> u8 {
    match state {
        ItemState::Reading => 0,
        ItemState::Queued => 1,
        _ => 2,
    }
}

/// The items to list: filtered by status and lane, then ordered by lane (display order,
/// unfiled last), reading before queued before done, priority, then title.
#[must_use]
pub fn rows<'a>(
    items: &'a [Item],
    sections: &[Section],
    status: LibraryStatus,
    lane: Option<SectionId>,
) -> Vec<&'a Item> {
    let lane_rank = |item: &Item| {
        item.section_id
            .and_then(|id| sections.iter().position(|section| section.id == id))
            .unwrap_or(usize::MAX)
    };
    let mut rows: Vec<&Item> = items
        .iter()
        .filter(|item| status.includes(item.state))
        .filter(|item| lane.is_none_or(|lane| item.section_id == Some(lane)))
        .collect();
    rows.sort_by(|a, b| {
        lane_rank(a)
            .cmp(&lane_rank(b))
            .then_with(|| state_rank(a.state).cmp(&state_rank(b.state)))
            .then_with(|| a.priority.total_cmp(&b.priority))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then_with(|| a.title.cmp(&b.title))
    });
    rows
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{rows, status_label, LibraryStatus};
    use lestuds_core::{Item, ItemState, Medium, NewItem, Section, SectionKind};

    fn section(name: &str, position: i32) -> Section {
        Section {
            id: lestuds_core::SectionId::new(),
            name: name.to_owned(),
            kind: SectionKind::Evergreen,
            position,
            is_focus: false,
            colour: None,
        }
    }

    fn item(title: &str, state: ItemState, lane: Option<&Section>, priority: f64) -> Item {
        let mut item = Item::new(
            lestuds_core::ItemId::new(),
            NewItem {
                url: Some("https://example.test/a".to_owned()),
                title: title.to_owned(),
                medium: Medium::Article,
                section_id: None,
                est_minutes: None,
            },
            time::OffsetDateTime::UNIX_EPOCH,
        )
        .expect("item");
        item.state = state;
        item.section_id = lane.map(|lane| lane.id);
        item.priority = priority;
        item
    }

    fn titles(rows: &[&Item]) -> Vec<String> {
        rows.iter().map(|item| item.title.clone()).collect()
    }

    #[test]
    fn order_is_lane_then_state_then_priority_then_title() {
        let (a, b) = (section("A", 0), section("B", 1));
        let items = vec![
            item("unfiled", ItemState::Queued, None, 1.0),
            item("b queued", ItemState::Queued, Some(&b), 1.0),
            item("a done", ItemState::Done, Some(&a), 1.0),
            item("a queued low", ItemState::Queued, Some(&a), 2.0),
            item("a queued high", ItemState::Queued, Some(&a), 1.0),
            item("a reading", ItemState::Reading, Some(&a), 9.0),
            item("A queued tie", ItemState::Queued, Some(&a), 1.0),
        ];
        let sections = [a, b];
        let all = rows(&items, &sections, LibraryStatus::All, None);
        assert_eq!(
            titles(&all),
            [
                "a reading",
                "a queued high",
                "A queued tie",
                "a queued low",
                "a done",
                "b queued",
                "unfiled"
            ]
        );
    }

    #[test]
    fn status_filter_never_lists_inbox_or_archived() {
        let a = section("A", 0);
        let items = vec![
            item("inbox", ItemState::Inbox, Some(&a), 1.0),
            item("archived", ItemState::Archived, Some(&a), 1.0),
            item("queued", ItemState::Queued, Some(&a), 1.0),
            item("reading", ItemState::Reading, Some(&a), 1.0),
            item("done", ItemState::Done, Some(&a), 1.0),
        ];
        let sections = [a];
        let titles_of = |status| titles(&rows(&items, &sections, status, None));
        assert_eq!(titles_of(LibraryStatus::Active), ["reading", "queued"]);
        assert_eq!(titles_of(LibraryStatus::Done), ["done"]);
        assert_eq!(titles_of(LibraryStatus::All), ["reading", "queued", "done"]);
    }

    #[test]
    fn lane_filter_keeps_one_lane() {
        let (a, b) = (section("A", 0), section("B", 1));
        let items = vec![
            item("in a", ItemState::Queued, Some(&a), 1.0),
            item("in b", ItemState::Queued, Some(&b), 1.0),
            item("unfiled", ItemState::Queued, None, 1.0),
        ];
        let b_id = b.id;
        let sections = [a, b];
        let only_b = rows(&items, &sections, LibraryStatus::Active, Some(b_id));
        assert_eq!(titles(&only_b), ["in b"]);
    }

    #[test]
    fn status_words() {
        assert_eq!(status_label(ItemState::Queued), "Queued");
        assert_eq!(status_label(ItemState::Reading), "In progress");
        assert_eq!(status_label(ItemState::Done), "Done");
    }
}
