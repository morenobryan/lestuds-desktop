//! Per-field echo bookkeeping for native text fields (ruling R9).
//!
//! The front end owns a field's text while it is focused and adopts Rust's text
//! only when the field's `revision` increases. A revision therefore moves only
//! when Rust's buffer differs from the last text the front end sent: a clear
//! after capture, a digit-filtered port, a restore on cancel.

use std::collections::HashMap;

use serde::Serialize;

use super::command::FieldId;

/// A text value the front end renders: the text and the revision it may adopt it at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TextValue {
    /// Rust's current buffer.
    pub text: String,
    /// Increases only on a Rust-originated change.
    pub revision: u64,
}

#[derive(Debug, Default)]
struct Echo {
    /// The text the front end last sent, or the last text Rust handed out.
    known: String,
    revision: u64,
}

/// Echo state for every field the core has seen.
#[derive(Debug, Default)]
pub struct TextEcho {
    fields: HashMap<FieldId, Echo>,
}

impl TextEcho {
    /// Record what the front end's field now contains.
    pub fn record_sent(&mut self, field: FieldId, text: &str) {
        let echo = self.fields.entry(field).or_default();
        text.clone_into(&mut echo.known);
    }

    /// The value to render for `field`, whose Rust-side buffer holds `current`.
    pub fn value(&mut self, field: FieldId, current: &str) -> TextValue {
        let echo = self.fields.entry(field).or_default();
        if echo.known != current {
            current.clone_into(&mut echo.known);
            echo.revision += 1;
        }
        TextValue {
            text: current.to_owned(),
            revision: echo.revision,
        }
    }
}
