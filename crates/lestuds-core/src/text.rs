//! Text-analysis helpers (reading-time estimates, etc.).

/// Estimate reading minutes from a word count at 230 wpm.
///
/// Returns at least 1 for any input, using integer arithmetic only.
#[must_use]
pub fn reading_minutes(words: u32) -> u32 {
    let computed = (words.saturating_add(229)) / 230;
    computed.max(1)
}

/// The longest estimate a person can enter, in minutes.
pub const MAX_ESTIMATE_MINUTES: u32 = 10_000;

/// Parse a typed duration into minutes.
///
/// Accepts `90`, `90m`, `90 min`, `1h`, `1h30`, `1h 30m`, `1:30` and `1.5h`, in any case.
/// Returns `None` for empty text, zero, anything it cannot read, or more than
/// [`MAX_ESTIMATE_MINUTES`].
#[must_use]
pub fn parse_duration_minutes(input: &str) -> Option<u32> {
    let text = input.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    let minutes = parse_clock(&text)
        .or_else(|| parse_hours_decimal(&text))
        .or_else(|| parse_units(&text))?;
    (1..=MAX_ESTIMATE_MINUTES)
        .contains(&minutes)
        .then_some(minutes)
}

/// `h:mm`.
fn parse_clock(text: &str) -> Option<u32> {
    let (hours, minutes) = text.split_once(':')?;
    let hours = parse_digits(hours.trim())?;
    let minutes = parse_digits(minutes.trim())?;
    if minutes >= 60 {
        return None;
    }
    hours.checked_mul(60)?.checked_add(minutes)
}

/// `1.5h`, `0.5 hours`.
fn parse_hours_decimal(text: &str) -> Option<u32> {
    let number = text
        .strip_suffix("hours")
        .or_else(|| text.strip_suffix("hour"))
        .or_else(|| text.strip_suffix("hrs"))
        .or_else(|| text.strip_suffix("hr"))
        .or_else(|| text.strip_suffix('h'))?
        .trim();
    let (whole, fraction) = number.split_once('.')?;
    let whole = if whole.is_empty() {
        0
    } else {
        parse_digits(whole)?
    };
    if fraction.is_empty() || fraction.len() > 2 {
        return None;
    }
    let hundredths = parse_digits(fraction)? * if fraction.len() == 1 { 10 } else { 1 };
    let total = whole
        .checked_mul(60)?
        .checked_add((hundredths * 60 + 50) / 100)?;
    Some(total)
}

/// `90`, `90m`, `1h`, `1h30`, `1h 30m`.
fn parse_units(text: &str) -> Option<u32> {
    let mut rest = text;
    let mut total: u32 = 0;
    let mut seen_hours = false;
    let mut seen_any = false;
    while !rest.is_empty() {
        rest = rest.trim_start();
        let digits_end = rest
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits_end == 0 {
            return None;
        }
        let value = parse_digits(&rest[..digits_end])?;
        rest = rest[digits_end..].trim_start();
        let unit_end = rest
            .find(|character: char| !character.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (unit, after) = rest.split_at(unit_end);
        rest = after;
        match unit {
            "h" | "hr" | "hrs" | "hour" | "hours" if !seen_hours => {
                seen_hours = true;
                total = total.checked_add(value.checked_mul(60)?)?;
            }
            "m" | "min" | "mins" | "minute" | "minutes" if rest.trim().is_empty() => {
                total = total.checked_add(value)?;
            }
            "" if !seen_any => {
                total = value;
                return rest.trim().is_empty().then_some(total);
            }
            // A bare number after hours is minutes: `1h30`.
            "" if seen_hours && rest.trim().is_empty() => {
                total = total.checked_add(value)?;
            }
            _ => return None,
        }
        seen_any = true;
    }
    seen_any.then_some(total)
}

fn parse_digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod duration_tests {
    use super::parse_duration_minutes as parse;

    #[test]
    fn reads_the_documented_forms() {
        for (input, minutes) in [
            ("90", 90),
            ("90m", 90),
            ("90 min", 90),
            ("45", 45),
            ("1h", 60),
            ("2H", 120),
            ("1h30", 90),
            ("1h 30m", 90),
            ("1h30m", 90),
            ("1:30", 90),
            ("0:45", 45),
            ("1.5h", 90),
            ("  25 ", 25),
            ("10000", 10_000),
        ] {
            assert_eq!(parse(input), Some(minutes), "{input}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        for input in [
            "",
            "  ",
            "0",
            "0m",
            "0h",
            "abc",
            "-5",
            "1:75",
            "1h 2h",
            "30m 1h",
            "10001",
            "1.h",
            "h",
            "1h30x",
            "99999999999",
            "1,5h",
            "1::30",
        ] {
            assert_eq!(parse(input), None, "{input:?}");
        }
    }
}
