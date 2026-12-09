//! Theme values the running app reads. The full token tables and the `Theme.swift`
//! generator live in the `lestuds-themegen` crate, which the app does not depend on.

/// How many line colours there are; lane order wraps around this.
pub const LANE_COLOURS: usize = 8;

/// Reader line height is the body size times this factor.
pub const READER_LINE_HEIGHT_FACTOR: f32 = 1.62;

/// The line colour index of the lane at `position` in the controller's lane order.
#[must_use]
pub const fn lane_colour_index(position: usize) -> u8 {
    // Reduced mod 8 first, so the narrowing cast cannot lose bits.
    #[allow(clippy::cast_possible_truncation)]
    {
        (position % LANE_COLOURS) as u8
    }
}

/// The line colour index of `section` at `position` in the lane order: the
/// colour chosen for it, or the position colour when it is automatic.
#[must_use]
pub fn lane_colour(section: &lestuds_core::Section, position: usize) -> u8 {
    section
        .colour
        .filter(|&colour| usize::from(colour) < LANE_COLOURS)
        .unwrap_or_else(|| lane_colour_index(position))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_lane_colour_wins_over_position() {
        let mut section = lestuds_core::Section {
            id: lestuds_core::SectionId::new(),
            name: "Rust".to_owned(),
            kind: lestuds_core::SectionKind::Evergreen,
            position: 0,
            is_focus: false,
            colour: None,
        };
        assert_eq!(lane_colour(&section, 3), 3);
        section.colour = Some(6);
        assert_eq!(lane_colour(&section, 3), 6);
        section.colour = Some(9);
        assert_eq!(
            lane_colour(&section, 3),
            3,
            "an out-of-range value is ignored"
        );
    }

    #[test]
    fn lane_colour_index_follows_lane_order_and_wraps_at_eight() {
        for position in 0..8 {
            assert_eq!(usize::from(lane_colour_index(position)), position);
        }
        assert_eq!(lane_colour_index(8), 0);
        assert_eq!(lane_colour_index(9), 1);
        assert_eq!(lane_colour_index(17), 1);
        // Stable: the same position always yields the same index.
        assert_eq!(lane_colour_index(5), lane_colour_index(5));
        assert_eq!(LANE_COLOURS, 8);
    }

    #[test]
    fn the_reader_line_height_factor_is_the_board_value() {
        assert!((READER_LINE_HEIGHT_FACTOR - 1.62).abs() < f32::EPSILON);
    }
}
