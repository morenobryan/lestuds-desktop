//! Small shared builders: ids, instants, the label words not in the desktop's helpers.

use lestuds_core::{ItemId, ItemState, Medium, Place, SectionId};
use lestuds_desktop::app::view::duration_label;
use lestuds_desktop::medium_label;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

use crate::dto::EstimatePreset;
use crate::error::MobileError;

pub fn item_id(text: &str) -> Result<ItemId, MobileError> {
    text.parse()
        .map_err(|_| MobileError::invalid(format!("{text:?} is not an item id")))
}

pub fn section_id(text: &str) -> Result<SectionId, MobileError> {
    text.parse()
        .map_err(|_| MobileError::invalid(format!("{text:?} is not a lane id")))
}

pub fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

pub fn parse_instant(text: &str) -> Result<OffsetDateTime, MobileError> {
    OffsetDateTime::parse(text, &Rfc3339)
        .map_err(|_| MobileError::invalid(format!("{text:?} is not an RFC 3339 time")))
}

/// `Article`, `Paper` and so on.
pub fn kind(medium: Medium) -> String {
    medium_label(medium).to_owned()
}

/// `15 min`, or an em dash while there is no estimate.
pub fn length(minutes: Option<u32>) -> String {
    lestuds_desktop::app::view::length_label(minutes)
}

pub const fn place_label(place: Place) -> &'static str {
    match place {
        Place::Desk => "Desk",
        Place::Phone => "Phone",
        Place::Bed => "Bed",
    }
}

/// The minutes the estimate menus offer as one-tap presets (the Mac's list).
pub const ESTIMATE_PRESETS: [u32; 5] = [15, 30, 45, 60, 120];

pub fn estimate_presets() -> Vec<EstimatePreset> {
    ESTIMATE_PRESETS
        .iter()
        .map(|&minutes| EstimatePreset {
            minutes,
            label: duration_label(minutes),
        })
        .collect()
}

/// The widget's time budgets, as one-tap choices.
pub const DEFAULT_MINUTES_CHOICES: [u32; 4] = [5, 15, 30, 60];

pub fn default_minutes_options() -> Vec<EstimatePreset> {
    DEFAULT_MINUTES_CHOICES
        .iter()
        .map(|&minutes| EstimatePreset {
            minutes,
            label: duration_label(minutes),
        })
        .collect()
}

/// Whether the kind needs a link to exist (`Medium::requires_url` is private to the core).
pub const fn needs_link(medium: Medium) -> bool {
    matches!(medium, Medium::Article | Medium::Paper | Medium::Video)
}

/// Whether the reader can open the item: an article that is queued or reading. One rule for
/// bench rows, list rows, search results and the detail's `openReader`.
pub const fn can_read(medium: Medium, state: ItemState) -> bool {
    matches!(medium, Medium::Article) && matches!(state, ItemState::Queued | ItemState::Reading)
}

/// `Progress` as a whole-percent word, `40%`, once it rounds above zero.
pub fn progress_label(progress: f64) -> Option<String> {
    lestuds_desktop::app::view::progress_label(progress)
}
