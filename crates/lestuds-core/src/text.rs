//! Text-analysis helpers (reading-time estimates, etc.).

/// Estimate reading minutes from a word count at 230 wpm.
///
/// Returns at least 1 for any input, using integer arithmetic only.
#[must_use]
pub fn reading_minutes(words: u32) -> u32 {
    let computed = (words.saturating_add(229)) / 230;
    computed.max(1)
}
