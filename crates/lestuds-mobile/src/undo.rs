//! Undo tokens: the newest few reversible commands, kept in memory.

use std::collections::VecDeque;

use lestuds_desktop::background::UndoAction;

/// How many undos the core remembers.
const CAPACITY: usize = 32;

#[derive(Default)]
pub struct UndoLog {
    next: u64,
    entries: VecDeque<(u64, UndoAction)>,
}

impl UndoLog {
    /// Remember `action` and return its token.
    pub fn push(&mut self, action: UndoAction) -> String {
        self.next += 1;
        let token = self.next;
        if self.entries.len() == CAPACITY {
            self.entries.pop_front();
        }
        self.entries.push_back((token, action));
        token.to_string()
    }

    /// Take the action for `token`; a token works once.
    pub fn take(&mut self, token: &str) -> Option<UndoAction> {
        let token: u64 = token.parse().ok()?;
        let index = self.entries.iter().position(|(held, _)| *held == token)?;
        self.entries.remove(index).map(|(_, action)| action)
    }
}
