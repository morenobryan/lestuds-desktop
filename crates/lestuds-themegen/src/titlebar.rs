//! Pure layout for the blended title bar.
//!
//! The window title bar is transparent and the app draws its own top bar under
//! the macOS traffic lights. These helpers hold the numbers so they can be tested
//! without a window.

/// Height of the app-drawn top bar, in logical pixels.
pub const BAR_HEIGHT: f32 = 52.0;

/// Left edge of the traffic lights, in logical pixels.
pub const TRAFFIC_LIGHT_X: f32 = 14.0;

/// Top edge of the traffic lights; centres the 14 px buttons in [`BAR_HEIGHT`].
pub const TRAFFIC_LIGHT_Y: f32 = 19.0;

/// Width reserved for the three traffic lights, including a gap before content.
const TRAFFIC_LIGHT_RESERVE: f32 = 88.0;

/// Left padding of the plain bar, used when the lights are hidden.
const PLAIN_INSET: f32 = 16.0;

/// Left inset of the bar's content for the given window state.
///
/// Windowed, it clears the traffic lights; in full screen they are hidden, so
/// the inset collapses to the plain padding.
#[must_use]
pub const fn leading_inset(fullscreen: bool) -> f32 {
    if fullscreen {
        PLAIN_INSET
    } else {
        TRAFFIC_LIGHT_RESERVE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windowed_inset_clears_the_traffic_lights() {
        // Three 14 px buttons spaced 20 px apart, starting at TRAFFIC_LIGHT_X.
        let lights_end = TRAFFIC_LIGHT_X + 54.0;
        assert!(leading_inset(false) > lights_end);
    }

    #[test]
    fn fullscreen_inset_collapses() {
        assert!(leading_inset(true) < leading_inset(false));
        assert!((leading_inset(true) - 16.0).abs() < f32::EPSILON);
    }

    #[test]
    fn lights_are_vertically_centred() {
        assert!((TRAFFIC_LIGHT_Y + 7.0 - BAR_HEIGHT / 2.0).abs() < 1.0);
    }

    #[test]
    fn harbor_titlebar_matches_board_height() {
        assert!((BAR_HEIGHT - 52.0).abs() < f32::EPSILON);
    }
}
