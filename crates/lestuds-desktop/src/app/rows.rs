//! Which list rows the front end already holds.
//!
//! Library, Inbox, Bench and Review frames are mostly rows, and the rows rarely change
//! while the cursor moves. [`HeldRows::strip`] takes a frame's rows out, names them with a
//! digest (`rowsKey`) and gives them back only when the front end does not hold that key.
//! What the cursor changes (`selected`, the Inbox row's delete controls) is cut out of the
//! rows first and travels beside them, so moving the cursor leaves the key alone.
//!
//! The front end keeps the last rows per list and fills omitted ones. An empty list has an
//! empty key and clears what the front end holds. A list that is not on screen keeps its
//! held key on both sides, so a tab visit costs nothing if the rows did not change.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::view::{BoardRow, InboxRow, LibraryRow, SuggestionCard, VerdictCard};
use super::view_state::ViewState;

/// The digests of the rows the front end holds, one per list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeldRows {
    library: Option<u64>,
    inbox: Option<u64>,
    review: Option<u64>,
    bench: Option<u64>,
}

/// Rows taken out of a frame. Only lists the front end does not hold are `Some`.
#[derive(Debug, Default)]
pub struct Stripped {
    library: Option<Vec<LibraryRow>>,
    inbox: Option<Vec<InboxRow>>,
    review: Option<(Vec<SuggestionCard>, Vec<VerdictCard>)>,
    bench: Option<Vec<BoardRow>>,
    /// What the front end holds once this frame is delivered.
    next: HeldRows,
}

fn digest(rows: &impl Hash) -> u64 {
    // `DefaultHasher::new` is keyed identically every time, so equal rows give equal digests.
    let mut hasher = DefaultHasher::new();
    rows.hash(&mut hasher);
    hasher.finish()
}

/// Name `rows` and decide whether they must travel.
///
/// Returns the key, whether the rows travel, and the digest to hold afterwards.
fn plan<T: Hash>(held: Option<u64>, rows: &T, empty: bool) -> (String, bool, Option<u64>) {
    if empty {
        return (String::new(), false, None);
    }
    let digest = digest(rows);
    (format!("{digest:016x}"), held != Some(digest), Some(digest))
}

impl HeldRows {
    /// Take the rows out of `view`, set each list's key and cursor fields, and report which
    /// lists must carry rows. Call [`Stripped::restore`] to put those back before encoding.
    pub fn strip(&self, view: &mut ViewState) -> Stripped {
        let mut out = Stripped {
            next: *self,
            ..Stripped::default()
        };
        if let Some(library) = view.library.as_mut() {
            library.selected_id = None;
            for row in &mut library.rows {
                if std::mem::take(&mut row.selected) {
                    library.selected_id = Some(row.id.clone());
                }
            }
            let (key, travels, next) = plan(self.library, &library.rows, library.rows.is_empty());
            library.rows_key = key;
            out.next.library = next;
            let rows = std::mem::take(&mut library.rows);
            out.library = travels.then_some(rows);
        }
        if let Some(inbox) = view.inbox.as_mut() {
            inbox.cursor_id = None;
            inbox.cursor_delete = None;
            inbox.cursor_delete_hint = None;
            for row in &mut inbox.rows {
                row.selected = false;
                if row.delete_hint.is_some() || row.delete.is_some() {
                    inbox.cursor_id = Some(row.id.clone());
                    inbox.cursor_delete = row.delete.take();
                    inbox.cursor_delete_hint = row.delete_hint.take();
                }
            }
            let (key, travels, next) = plan(self.inbox, &inbox.rows, inbox.rows.is_empty());
            inbox.rows_key = key;
            out.next.inbox = next;
            let rows = std::mem::take(&mut inbox.rows);
            out.inbox = travels.then_some(rows);
        }
        if let Some(review) = view.review.as_mut() {
            review.selected_suggestion_id = None;
            review.selected_verdict_id = None;
            for card in &mut review.suggestions {
                if std::mem::take(&mut card.selected) {
                    review.selected_suggestion_id = Some(card.id.clone());
                }
            }
            for card in &mut review.verdicts {
                if std::mem::take(&mut card.selected) {
                    review.selected_verdict_id = Some(card.id.clone());
                }
            }
            let empty = review.suggestions.is_empty() && review.verdicts.is_empty();
            let (key, travels, next) =
                plan(self.review, &(&review.suggestions, &review.verdicts), empty);
            review.rows_key = key;
            out.next.review = next;
            let cards = (
                std::mem::take(&mut review.suggestions),
                std::mem::take(&mut review.verdicts),
            );
            out.review = travels.then_some(cards);
        }
        if let Some(bench) = view.bench.as_mut() {
            bench.selected_id = None;
            for row in &mut bench.board {
                if std::mem::take(&mut row.selected) {
                    bench.selected_id = Some(row.id.clone());
                }
            }
            let (key, travels, next) = plan(self.bench, &bench.board, bench.board.is_empty());
            bench.rows_key = key;
            out.next.bench = next;
            let rows = std::mem::take(&mut bench.board);
            out.bench = travels.then_some(rows);
        }
        out
    }
}

impl Stripped {
    /// Whether any list carries rows in this frame, which makes it unfit to coalesce.
    #[must_use]
    pub const fn carries_rows(&self) -> bool {
        self.library.is_some()
            || self.inbox.is_some()
            || self.review.is_some()
            || self.bench.is_some()
    }

    /// Put the rows that must travel back into `view`.
    pub fn restore(&mut self, view: &mut ViewState) {
        if let (Some(rows), Some(library)) = (self.library.take(), view.library.as_mut()) {
            library.rows = rows;
        }
        if let (Some(rows), Some(inbox)) = (self.inbox.take(), view.inbox.as_mut()) {
            inbox.rows = rows;
        }
        if let (Some((suggestions, verdicts)), Some(review)) =
            (self.review.take(), view.review.as_mut())
        {
            review.suggestions = suggestions;
            review.verdicts = verdicts;
        }
        if let (Some(rows), Some(bench)) = (self.bench.take(), view.bench.as_mut()) {
            bench.board = rows;
        }
    }

    /// What the front end holds once the frame is delivered.
    #[must_use]
    pub const fn held_after(&self) -> HeldRows {
        self.next
    }
}

/// Drop the rows of a frame kept only for comparison with the next one.
pub fn clear_rows(view: &mut ViewState) {
    if let Some(library) = view.library.as_mut() {
        library.rows = Vec::new();
    }
    if let Some(inbox) = view.inbox.as_mut() {
        inbox.rows = Vec::new();
    }
    if let Some(review) = view.review.as_mut() {
        review.suggestions = Vec::new();
        review.verdicts = Vec::new();
    }
    if let Some(bench) = view.bench.as_mut() {
        bench.board = Vec::new();
    }
}
