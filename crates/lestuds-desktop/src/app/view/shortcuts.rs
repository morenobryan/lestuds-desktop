//! The keyboard shortcut sheet: every key the app answers, grouped by screen.

use serde::Serialize;

use crate::controller::SEARCH_PALETTE_HINTS;

/// One key and what it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShortcutRow {
    /// The key or keys, as printed on a chip.
    pub keys: String,
    /// What the key does.
    pub action: String,
}

/// The shortcuts of one screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShortcutGroup {
    /// The screen's name.
    pub title: String,
    /// Its shortcuts.
    pub rows: Vec<ShortcutRow>,
}

/// The sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutsView {
    /// `"Keyboard shortcuts"`.
    pub title: String,
    /// The close button, `"Close"`.
    pub close_label: String,
    /// `"Esc to close"`.
    pub footer: String,
    /// One group per screen.
    pub groups: Vec<ShortcutGroup>,
}

const ANYWHERE: &[(&str, &str)] = &[
    ("⌘1 / ⌘2 / ⌘3 / ⌘4", "Go to Bench, Inbox, Library or Review"),
    ("⌘K", "Search everything"),
    ("⌘,", "Settings"),
    ("⌘Z", "Undo Done, Snooze, File or Delete"),
    ("?", "This list"),
];
const BENCH: &[(&str, &str)] = &[
    ("j / k", "Move down or up"),
    ("⇧J / ⇧K", "Reorder the selected item"),
    ("↵", "Open"),
    ("x", "Mark done"),
    ("s", "Snooze"),
    ("f", "Focus or unfocus the lane"),
    ("/", "Next lane"),
    ("1 2 3 4", "5, 15, 30 or 60+ minutes"),
    ("d p b", "Desk, phone or bed"),
    ("i", "Inbox"),
    ("a / ⌘N", "Add anything"),
];
const INBOX: &[(&str, &str)] = &[
    ("j / k", "Move down or up"),
    ("space", "Select for a batch"),
    ("t", "File to a lane"),
    ("⌫ ⌫", "Delete (press twice)"),
    ("↵", "File to the highlighted lane"),
    ("Esc", "Close the lane list"),
];
const LIBRARY: &[(&str, &str)] = &[
    ("j / k", "Move down or up"),
    ("↵", "Open"),
    ("i", "Inbox"),
    ("Esc", "Back to the Bench"),
];
const READER: &[(&str, &str)] = &[
    ("o", "Open the original in your browser"),
    ("x", "Mark done"),
    ("s", "Snooze"),
    ("⌫ ⌫", "Delete (press twice)"),
    ("- / +", "Smaller or larger text"),
    ("[ / ]", "Narrower or wider column"),
    ("Esc / ⌘←", "Back to the list"),
];
const REVIEW: &[(&str, &str)] = &[
    ("j / k", "Move down or up"),
    ("a", "Accept, or confirm a delete"),
    ("r", "Reject or dismiss"),
    ("Tab or 1 / 2", "Switch tab"),
    ("Esc", "Back"),
];
const DETAIL: &[(&str, &str)] = &[
    ("o", "Open externally"),
    ("w", "Mark watched or read"),
    ("h", "Edit the position hint"),
    ("g", "Edit pages (Tab switches page and total)"),
    ("n", "Edit notes"),
    ("e", "Edit the estimate"),
    ("x", "Mark done"),
    ("⌫ ⌫", "Delete (press twice)"),
    ("Esc / ⌘←", "Back to the list"),
];

fn group(title: &str, rows: &[(&str, &str)]) -> ShortcutGroup {
    ShortcutGroup {
        title: title.to_owned(),
        rows: rows
            .iter()
            .map(|(keys, action)| ShortcutRow {
                keys: (*keys).to_owned(),
                action: (*action).to_owned(),
            })
            .collect(),
    }
}

/// The search palette's rows, read from its hint pairs.
fn search_group() -> ShortcutGroup {
    ShortcutGroup {
        title: "Search".to_owned(),
        rows: SEARCH_PALETTE_HINTS
            .iter()
            .map(|(keys, action)| ShortcutRow {
                keys: (*keys).to_owned(),
                action: sentence_case(action),
            })
            .collect(),
    }
}

/// Capitalise the first letter: the palette's hint actions are lower case, the sheet is not.
fn sentence_case(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(super) fn shortcuts_view() -> ShortcutsView {
    ShortcutsView {
        title: "Keyboard shortcuts".to_owned(),
        close_label: "Close".to_owned(),
        footer: "Esc to close".to_owned(),
        groups: vec![
            group("Anywhere", ANYWHERE),
            group("Bench", BENCH),
            group("Inbox", INBOX),
            group("Library", LIBRARY),
            group("Reader", READER),
            group("Review", REVIEW),
            group("Detail", DETAIL),
            search_group(),
        ],
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::shortcuts_view;

    #[test]
    fn every_group_has_rows_and_search_rows_come_from_its_hints() {
        let view = shortcuts_view();
        assert!(view.groups.iter().all(|group| !group.rows.is_empty()));
        let search = view.groups.last().expect("groups");
        assert_eq!(search.title, "Search");
        let pairs: Vec<(&str, &str)> = search
            .rows
            .iter()
            .map(|row| (row.keys.as_str(), row.action.as_str()))
            .collect();
        // Sentence case like every other group, and the Esc key spelled like the others.
        assert_eq!(pairs.first(), Some(&("↵", "Open")));
        assert_eq!(pairs.last(), Some(&("Esc", "Close")));
        // Review lists `a` once, for accept and for a confirmed delete; `d` is not listed.
        let review = view.groups.iter().find(|group| group.title == "Review");
        let review = review.expect("review group");
        let keys: Vec<&str> = review.rows.iter().map(|row| row.keys.as_str()).collect();
        assert!(keys.contains(&"a") && !keys.contains(&"d"));
        // `x` reads the same everywhere it appears, matching the Reader's "Mark done".
        assert!(view
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .filter(|row| row.keys == "x")
            .all(|row| row.action == "Mark done"));
    }
}
