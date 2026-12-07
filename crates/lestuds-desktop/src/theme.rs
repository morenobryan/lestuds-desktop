//! The Departure Board theme: colour, shadow, radius, spacing and type tokens.
//!
//! The values come from `docs/superpowers/plans/2026-12-06-departure-board.md` (the
//! near-black board and the printed timetable); the older Harbor tokens board is superseded. This module is pure: no I/O and no GPUI types, so the
//! token lookups and the WCAG contrast rules are unit-testable on any platform. The
//! native shell converts these values into its own colours and shadows.
//!
//! Depth rule: the board is ruled, not floating. Rows and columns are separated by
//! hairline rules; overlays (palette, sheets) keep their soft shadows.

/// The system appearance the theme follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    /// The light Harbor palette.
    #[default]
    Light,
    /// The dark palette.
    Dark,
}

/// An opaque sRGB colour as `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u32);

impl Rgb {
    /// The red, green and blue channels.
    #[must_use]
    pub const fn channels(self) -> (u8, u8, u8) {
        // Truncation to the masked byte is the intent.
        #[allow(clippy::cast_possible_truncation)]
        (
            (self.0 >> 16 & 0xff) as u8,
            (self.0 >> 8 & 0xff) as u8,
            (self.0 & 0xff) as u8,
        )
    }

    /// WCAG 2.x relative luminance.
    #[must_use]
    pub fn luminance(self) -> f64 {
        fn linear(channel: u8) -> f64 {
            let value = f64::from(channel) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        let (r, g, b) = self.channels();
        0.0722_f64.mul_add(linear(b), 0.7152_f64.mul_add(linear(g), 0.2126 * linear(r)))
    }
}

/// The WCAG 2.x contrast ratio between two colours, from 1.0 up to 21.0.
#[must_use]
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// One layer of a box shadow: offset-x is always zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowLayer {
    /// Vertical offset in px.
    pub y: f32,
    /// Blur radius in px.
    pub blur: f32,
    /// Spread radius in px (negative shrinks).
    pub spread: f32,
    /// Alpha of the palette's shadow colour, in `0.0..=1.0`.
    pub alpha: f32,
}

const fn layer(y: f32, blur: f32, spread: f32, alpha: f32) -> ShadowLayer {
    ShadowLayer {
        y,
        blur,
        spread,
        alpha,
    }
}

/// A named elevation from the tokens board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    /// Card and list panel.
    E1,
    /// Hero card and reader sheet.
    E2,
    /// Overlay: palette and popover.
    E3,
    /// Pill on a track and the active tab.
    Ep,
}

/// A surface step, used to choose state fills and the inner highlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// Ground: window and title bar.
    L0,
    /// Card: panels and the reader sheet.
    L1,
    /// Raised: selected tab or segment, and the dark hero card.
    L2,
    /// Overlay: palette and popover.
    L3,
}

/// How many line colours there are; lane order wraps around this.
pub const LANE_COLOURS: usize = 8;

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

/// A rgba fill: a colour and an alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    /// The colour.
    pub rgb: Rgb,
    /// Alpha in `0.0..=1.0`.
    pub alpha: f32,
}

/// Every colour role and elevation for one appearance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Which appearance this palette is.
    pub appearance: Appearance,
    /// L0 ground.
    pub ground: Rgb,
    /// L1 card.
    pub card: Rgb,
    /// L2 raised.
    pub raised: Rgb,
    /// L3 overlay.
    pub overlay: Rgb,
    /// Inset on L0 (tracks, search).
    pub inset0: Rgb,
    /// Inset on L1 and above (fields, secondary buttons, code).
    pub inset1: Rgb,
    /// The rule between board rows and under the header, and the hairline on L1.
    pub hairline: Rgb,
    /// The rule on L0: under the title bar, above the footer, between rows.
    pub hairline_ground: Rgb,
    /// Text.
    pub text: Rgb,
    /// Muted text.
    pub muted: Rgb,
    /// Accent.
    pub accent: Rgb,
    /// Text on the accent.
    pub on_accent: Rgb,
    /// Star glyph colour; glyphs only, never text.
    pub star: Rgb,
    /// Amber text colour.
    pub star_text: Rgb,
    /// Success.
    pub success: Rgb,
    /// Danger.
    pub danger: Rgb,
    /// Selected tint.
    pub selected: Rgb,
    /// Focus-lane tint.
    pub focus_tint: Rgb,
    /// Success tint.
    pub success_tint: Rgb,
    /// The lamp: the boarding row's strip and the Now chip fill. The only warm light.
    pub lamp: Rgb,
    /// Text on the lamp.
    pub on_lamp: Rgb,
    /// The boarding row's fill.
    pub boarding: Rgb,
    /// Secondary column ink (lane, kind, place).
    pub secondary: Rgb,
    /// The 1 pt border of outlined chips and quiet action chips.
    pub outline: Rgb,
    /// The active segment's fill on its track.
    pub thumb: Rgb,
    /// Key hint fill on an accent button.
    pub key_on_accent: Rgb,
    /// Key hint text on an accent button.
    pub key_on_accent_text: Rgb,
    /// Disabled text.
    pub disabled: Rgb,
    /// Hover fill on L1.
    pub hover_l1: Rgb,
    /// Hover fill on L0.
    pub hover_l0: Rgb,
    /// Pressed fill on L1.
    pub pressed_l1: Rgb,
    /// Pressed fill on L0.
    pub pressed_l0: Rgb,
    /// The colour every shadow layer is drawn in.
    pub shadow: Rgb,
    /// The scrim colour behind the palette.
    pub scrim: Rgba,
    /// The eight line colours lanes take in order (graphic marks only, never text).
    pub lanes: [Rgb; LANE_COLOURS],
    e1: &'static [ShadowLayer],
    e2: &'static [ShadowLayer],
    e3: &'static [ShadowLayer],
    ep: &'static [ShadowLayer],
    /// Alpha of the white inner highlight on L1, L2 and L3; `None` in light.
    highlights: Option<[f32; 3]>,
}

const LIGHT_E1: &[ShadowLayer] = &[layer(1.0, 1.0, 0.0, 0.03)];
const LIGHT_E2: &[ShadowLayer] = &[
    layer(1.0, 2.0, 0.0, 0.04),
    layer(4.0, 12.0, -2.0, 0.05),
    layer(16.0, 40.0, -12.0, 0.10),
];
const LIGHT_E3: &[ShadowLayer] = &[
    layer(2.0, 6.0, 0.0, 0.05),
    layer(12.0, 32.0, -6.0, 0.12),
    layer(32.0, 72.0, -20.0, 0.18),
];
const LIGHT_EP: &[ShadowLayer] = &[layer(1.0, 1.0, 0.0, 0.06)];

const DARK_E1: &[ShadowLayer] = &[layer(1.0, 1.0, 0.0, 0.16)];
const DARK_E2: &[ShadowLayer] = &[
    layer(1.0, 2.0, 0.0, 0.22),
    layer(8.0, 24.0, -6.0, 0.30),
    layer(24.0, 56.0, -16.0, 0.36),
];
const DARK_E3: &[ShadowLayer] = &[
    layer(2.0, 8.0, 0.0, 0.28),
    layer(20.0, 48.0, -8.0, 0.44),
    layer(40.0, 96.0, -24.0, 0.50),
];
const DARK_EP: &[ShadowLayer] = &[layer(1.0, 1.0, 0.0, 0.24)];

/// Light line colours: teal, cobalt, plum, brick, olive, steel, rose, indigo.
const LIGHT_LANES: [Rgb; LANE_COLOURS] = [
    Rgb(0x23_827D),
    Rgb(0x3A_5FB0),
    Rgb(0x84_489A),
    Rgb(0xA9_512F),
    Rgb(0x6C_7A26),
    Rgb(0x3F_6F8F),
    Rgb(0xA8_456B),
    Rgb(0x54_50B0),
];

/// Dark line colours, in the same order.
const DARK_LANES: [Rgb; LANE_COLOURS] = [
    Rgb(0x5F_C2BB),
    Rgb(0x7F_9CF0),
    Rgb(0xC0_8AD6),
    Rgb(0xE0_8A6A),
    Rgb(0xB4_C26A),
    Rgb(0x86_B3D3),
    Rgb(0xE5_8AAE),
    Rgb(0x9C_98F0),
];

/// The light palette: the printed timetable.
pub const LIGHT: Palette = Palette {
    appearance: Appearance::Light,
    ground: Rgb(0xF5_F3EE),
    card: Rgb(0xFF_FFFF),
    raised: Rgb(0xFF_FFFF),
    overlay: Rgb(0xFF_FFFF),
    inset0: Rgb(0xEB_E8E1),
    inset1: Rgb(0xEF_ECE6),
    hairline: Rgb(0xDE_DAD1),
    hairline_ground: Rgb(0xDE_DAD1),
    text: Rgb(0x11_1214),
    muted: Rgb(0x5E_6064),
    accent: Rgb(0x11_1214),
    on_accent: Rgb(0xF5_F3EE),
    star: Rgb(0xB0_7400),
    star_text: Rgb(0x8A_5A00),
    success: Rgb(0x1F_7340),
    danger: Rgb(0xB3_261E),
    selected: Rgb(0xE8_E5DD),
    focus_tint: Rgb(0xFF_F1CF),
    success_tint: Rgb(0xE6_F0E8),
    key_on_accent: Rgb(0x2B_2D31),
    key_on_accent_text: Rgb(0xF5_F3EE),
    disabled: Rgb(0x8E_9094),
    hover_l1: Rgb(0xF8_F6F2),
    hover_l0: Rgb(0xED_EAE3),
    pressed_l1: Rgb(0xF0_EDE7),
    pressed_l0: Rgb(0xE5_E2DA),
    lamp: Rgb(0xC9_8A00),
    on_lamp: Rgb(0x11_1214),
    boarding: Rgb(0xFF_F7E0),
    secondary: Rgb(0x3A_3C40),
    outline: Rgb(0xA9_AAA6),
    thumb: Rgb(0xFF_FFFF),
    shadow: Rgb(0x11_1214),
    scrim: Rgba {
        rgb: Rgb(0x11_1214),
        alpha: 0.16,
    },
    lanes: LIGHT_LANES,
    e1: LIGHT_E1,
    e2: LIGHT_E2,
    e3: LIGHT_E3,
    ep: LIGHT_EP,
    highlights: None,
};

/// The dark palette: the board.
pub const DARK: Palette = Palette {
    appearance: Appearance::Dark,
    ground: Rgb(0x11_1214),
    card: Rgb(0x17_181B),
    raised: Rgb(0x1D_1E22),
    overlay: Rgb(0x23_2529),
    inset0: Rgb(0x0C_0D0E),
    inset1: Rgb(0x23_2529),
    hairline: Rgb(0x2A_2C30),
    hairline_ground: Rgb(0x2A_2C30),
    text: Rgb(0xF4_F4F2),
    muted: Rgb(0x9A_9CA0),
    accent: Rgb(0xF4_F4F2),
    on_accent: Rgb(0x11_1214),
    star: Rgb(0xF2_A900),
    star_text: Rgb(0xF2_A900),
    success: Rgb(0x6F_CF8E),
    danger: Rgb(0xE0_7A76),
    selected: Rgb(0x23_2529),
    focus_tint: Rgb(0x2A_2416),
    success_tint: Rgb(0x1B_2A22),
    key_on_accent: Rgb(0xD2_D3D1),
    key_on_accent_text: Rgb(0x11_1214),
    disabled: Rgb(0x5B_5D61),
    hover_l1: Rgb(0x1D_1E22),
    hover_l0: Rgb(0x17_181B),
    pressed_l1: Rgb(0x14_1518),
    pressed_l0: Rgb(0x0E_0F10),
    lamp: Rgb(0xF2_A900),
    on_lamp: Rgb(0x11_1214),
    boarding: Rgb(0x19_1A1D),
    secondary: Rgb(0xC9_CACC),
    outline: Rgb(0x4A_4D53),
    thumb: Rgb(0x4A_4D53),
    shadow: Rgb(0x00_0000),
    scrim: Rgba {
        rgb: Rgb(0x00_0000),
        alpha: 0.45,
    },
    lanes: DARK_LANES,
    e1: DARK_E1,
    e2: DARK_E2,
    e3: DARK_E3,
    ep: DARK_EP,
    highlights: Some([0.04, 0.05, 0.06]),
};

/// The palette for an appearance.
#[must_use]
pub const fn palette(appearance: Appearance) -> &'static Palette {
    match appearance {
        Appearance::Light => &LIGHT,
        Appearance::Dark => &DARK,
    }
}

impl Palette {
    /// The surface colour of a level.
    #[must_use]
    pub const fn surface(&self, level: Level) -> Rgb {
        match level {
            Level::L0 => self.ground,
            Level::L1 => self.card,
            Level::L2 => self.raised,
            Level::L3 => self.overlay,
        }
    }

    /// The shadow layers of an elevation, in paint order.
    #[must_use]
    pub const fn shadow_layers(&self, elevation: Elevation) -> &'static [ShadowLayer] {
        match elevation {
            Elevation::E1 => self.e1,
            Elevation::E2 => self.e2,
            Elevation::E3 => self.e3,
            Elevation::Ep => self.ep,
        }
    }

    /// The alpha of the white inner highlight on a level, dark only.
    ///
    /// Light never draws one, and L0 has none in either appearance.
    #[must_use]
    pub const fn highlight_alpha(&self, level: Level) -> Option<f32> {
        match (self.highlights, level) {
            (Some([l1, _, _]), Level::L1) => Some(l1),
            (Some([_, l2, _]), Level::L2) => Some(l2),
            (Some([_, _, l3]), Level::L3) => Some(l3),
            _ => None,
        }
    }

    /// The hover fill on a level: fill only, never a shadow change.
    #[must_use]
    pub const fn hover_fill(&self, on: Level) -> Rgb {
        match on {
            Level::L0 => self.hover_l0,
            Level::L1 | Level::L2 | Level::L3 => self.hover_l1,
        }
    }

    /// The pressed fill on a level; a pressed control drops its `ep` shadow.
    #[must_use]
    pub const fn pressed_fill(&self, on: Level) -> Rgb {
        match on {
            Level::L0 => self.pressed_l0,
            Level::L1 | Level::L2 | Level::L3 => self.pressed_l1,
        }
    }

    /// The two focus-ring layers around a control sitting on `parent`, in paint order
    /// (GPUI paints later shadows on top): the 4 px accent first, then the 2 px gap in
    /// the parent surface over it, leaving a 2 px gap plus a 2 px ring.
    #[must_use]
    pub const fn focus_ring(&self, parent: Level) -> [(Rgb, f32); 2] {
        [(self.accent, 4.0), (self.surface(parent), 2.0)]
    }
}

/// Radii in px.
pub mod radius {
    /// Key hint.
    pub const XS: f32 = 4.0;
    /// Title-bar tab, field, search.
    pub const SM: f32 = 6.0;
    /// Row, menu item.
    pub const MD: f32 = 7.0;
    /// Lane tab, preview inset.
    pub const LG: f32 = 8.0;
    /// Panel, popover, palette.
    pub const XL: f32 = 8.0;
    /// Hero card, reader sheet.
    pub const XL2: f32 = 12.0;
    /// Segment, button, chip.
    pub const PILL: f32 = 999.0;
}

/// The spacing scale in px.
pub const SPACING: [f32; 10] = [2.0, 4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0, 40.0, 56.0];

/// The bundled font families.
pub mod font {
    /// Serif for titles and the reader.
    pub const SERIF: &str = "Newsreader";
    /// Sans for the interface.
    pub const SANS: &str = "Instrument Sans";
}

/// One text style: size and line height in px, and a CSS weight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeStyle {
    /// The family.
    pub family: &'static str,
    /// The CSS weight (400 to 700).
    pub weight: u16,
    /// Size in px.
    pub size: f32,
    /// Line height in px.
    pub line: f32,
    /// Letter spacing in em (negative tightens). GPUI has no letter spacing, so
    /// only the native front end applies it.
    pub tracking_em: f32,
}

const fn style(family: &'static str, weight: u16, size: f32, line: f32) -> TypeStyle {
    TypeStyle {
        family,
        weight,
        size,
        line,
        tracking_em: 0.0,
    }
}

const fn tracked(base: TypeStyle, tracking_em: f32) -> TypeStyle {
    TypeStyle {
        tracking_em,
        ..base
    }
}

/// Layout numbers every front end shares, so breakpoints have one source.
pub mod layout {
    /// The reader shows its side columns from this window width (px).
    pub const READER_SIDE_COLUMNS_MIN: f32 = 1000.0;
    /// The detail screen puts its metadata rail beside the card from this width (px).
    pub const DETAIL_SIDE_COLUMN_MIN: f32 = 900.0;
    /// Reader line height is the body size times this factor.
    pub const READER_LINE_HEIGHT_FACTOR: f32 = 1.62;

    /// Whether the reader has side columns at `width`.
    #[must_use]
    pub fn reader_has_side_columns(width: f32) -> bool {
        width >= READER_SIDE_COLUMNS_MIN
    }

    /// Whether the detail screen has its side column at `width`.
    #[must_use]
    pub fn detail_has_side_column(width: f32) -> bool {
        width >= DETAIL_SIDE_COLUMN_MIN
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn side_columns_collapse_below_desktop_width() {
            assert!(!reader_has_side_columns(999.0));
            assert!(reader_has_side_columns(1000.0));
        }

        #[test]
        fn detail_stacks_below_wide_breakpoint() {
            assert!(!detail_has_side_column(899.0));
            assert!(detail_has_side_column(900.0));
        }
    }
}

/// The type scale from the tokens board. GPUI 0.2.2 has no letter spacing, so the
/// board's tracking is not applied (recorded in the task report).
pub mod ty {
    use super::{font, style, tracked, TypeStyle};

    /// Display: Newsreader 600, 52/56.
    pub const DISPLAY: TypeStyle = tracked(style(font::SERIF, 600, 52.0, 56.0), -0.02);
    /// Heading: Newsreader 500, 40/44.
    pub const HEADING: TypeStyle = tracked(style(font::SERIF, 500, 40.0, 44.0), -0.01);
    /// Section: Newsreader 600, 26/32.
    pub const SECTION: TypeStyle = style(font::SERIF, 600, 26.0, 32.0);
    /// Row title: Newsreader 500, 20/26.
    pub const TITLE: TypeStyle = style(font::SERIF, 500, 20.0, 26.0);
    /// Body: Instrument Sans 400, 15/22.
    pub const BODY: TypeStyle = style(font::SANS, 400, 15.0, 22.0);
    /// Label: Instrument Sans 600, 14/20.
    pub const LABEL: TypeStyle = style(font::SANS, 600, 14.0, 20.0);
    /// Meta: Instrument Sans 500, 13/18.
    pub const META: TypeStyle = style(font::SANS, 500, 13.0, 18.0);
    /// Meta caps: Instrument Sans 700, 12/16.
    pub const CAPS: TypeStyle = tracked(style(font::SANS, 700, 12.0, 16.0), 0.08);
    /// Key hint: Instrument Sans 600, 11/18.
    pub const KEY: TypeStyle = style(font::SANS, 600, 11.0, 18.0);
    /// The board's title, the moment sentence: Instrument Sans 600, 32/38.
    pub const BOARD: TypeStyle = tracked(style(font::SANS, 600, 32.0, 38.0), -0.015);
    /// A board column head: Instrument Sans 700, 12/16, caps.
    pub const COLUMN: TypeStyle = tracked(style(font::SANS, 700, 12.0, 16.0), 0.14);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: [&Palette; 2] = [&LIGHT, &DARK];

    fn ratio(fg: Rgb, bg: Rgb) -> f64 {
        contrast_ratio(fg, bg)
    }

    fn assert_text(name: &str, fg: Rgb, bg: Rgb) {
        let value = ratio(fg, bg);
        assert!(value >= 4.5, "{name}: {value:.2} is below 4.5:1");
    }

    #[test]
    fn contrast_ratio_matches_the_wcag_definition() {
        assert!((contrast_ratio(Rgb(0x00_0000), Rgb(0xFF_FFFF)) - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(Rgb(0x12_3456), Rgb(0x12_3456)) - 1.0).abs() < 1e-9);
        // Symmetric.
        let (a, b) = (Rgb(0x1D_5FD1), Rgb(0xEB_F1FB));
        assert!((contrast_ratio(a, b) - contrast_ratio(b, a)).abs() < 1e-12);
    }

    #[test]
    fn the_board_figures_reproduce() {
        // Spot-check against the figures computed for the Departure Board palette.
        assert!((ratio(LIGHT.text, LIGHT.ground) - 16.90).abs() < 0.02);
        assert!((ratio(LIGHT.muted, LIGHT.card) - 6.30).abs() < 0.02);
        assert!(ratio(DARK.accent, DARK.card) > 15.0);
        assert!((ratio(DARK.muted, DARK.ground) - 6.82).abs() < 0.02);
        assert!((ratio(LIGHT.star, LIGHT.ground) - 3.54).abs() < 0.02);
        assert!((ratio(DARK.on_lamp, DARK.lamp) - 9.33).abs() < 0.02);
    }

    #[test]
    fn every_text_pair_meets_four_and_a_half() {
        for p in BOTH {
            let tag = format!("{:?}", p.appearance);
            for (surface, level) in [
                (p.ground, "L0"),
                (p.card, "L1"),
                (p.raised, "L2"),
                (p.overlay, "L3"),
            ] {
                assert_text(&format!("{tag} text/{level}"), p.text, surface);
                assert_text(&format!("{tag} muted/{level}"), p.muted, surface);
            }
            assert_text(&format!("{tag} muted/inset0"), p.muted, p.inset0);
            assert_text(&format!("{tag} muted/inset1"), p.muted, p.inset1);
            assert_text(&format!("{tag} text/thumb"), p.text, p.thumb);
            assert_text(&format!("{tag} text/inset1"), p.text, p.inset1);
            assert_text(&format!("{tag} muted/selected"), p.muted, p.selected);
            assert_text(&format!("{tag} accent/selected"), p.accent, p.selected);
            assert_text(&format!("{tag} accent/L1"), p.accent, p.card);
            assert_text(&format!("{tag} on-accent/accent"), p.on_accent, p.accent);
            assert_text(
                &format!("{tag} key/key-on-accent"),
                p.key_on_accent_text,
                p.key_on_accent,
            );
            assert_text(&format!("{tag} star-text/L0"), p.star_text, p.ground);
            assert_text(&format!("{tag} star-text/L1"), p.star_text, p.card);
            assert_text(
                &format!("{tag} star-text/lane-tint"),
                p.star_text,
                p.focus_tint,
            );
            assert_text(&format!("{tag} text/lane-tint"), p.text, p.focus_tint);
            assert_text(
                &format!("{tag} success/success-tint"),
                p.success,
                p.success_tint,
            );
            assert_text(&format!("{tag} danger/L1"), p.danger, p.card);
            assert_text(&format!("{tag} danger/L0"), p.danger, p.ground);
            // The board: the lamp's text, the boarding row, the column inks and Later rows.
            assert_text(&format!("{tag} on-lamp/lamp"), p.on_lamp, p.lamp);
            assert_text(&format!("{tag} text/boarding"), p.text, p.boarding);
            assert_text(&format!("{tag} muted/boarding"), p.muted, p.boarding);
            assert_text(
                &format!("{tag} star-text/boarding"),
                p.star_text,
                p.boarding,
            );
            for (surface, level) in [
                (p.ground, "L0"),
                (p.boarding, "boarding"),
                (p.selected, "selected"),
            ] {
                assert_text(&format!("{tag} secondary/{level}"), p.secondary, surface);
                assert_text(&format!("{tag} danger/{level}"), p.danger, surface);
            }
        }
    }

    /// Every surface a lane swatch or the FITS chip can sit on.
    fn marked_surfaces(p: &Palette) -> [(&'static str, Rgb); 9] {
        [
            ("ground", p.ground),
            ("card", p.card),
            ("raised", p.raised),
            ("overlay", p.overlay),
            ("selected", p.selected),
            ("boarding", p.boarding),
            ("hover-l0", p.hover_l0),
            ("inset1", p.inset1),
            ("focus-tint", p.focus_tint),
        ]
    }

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
    fn the_eight_line_colours_are_distinct_in_each_appearance() {
        for p in BOTH {
            for (i, a) in p.lanes.iter().enumerate() {
                for b in p.lanes.iter().skip(i + 1) {
                    assert_ne!(a, b, "{:?}", p.appearance);
                }
            }
        }
    }

    #[test]
    fn every_line_colour_clears_three_to_one_as_a_graphic_on_every_surface() {
        for p in BOTH {
            for (index, lane) in p.lanes.iter().enumerate() {
                for (surface, fill) in marked_surfaces(p) {
                    let value = ratio(*lane, fill);
                    assert!(
                        value >= 3.0,
                        "{:?} lane {index} on {surface}: {value:.2} is below 3:1",
                        p.appearance
                    );
                }
            }
        }
    }

    #[test]
    fn signal_green_reads_as_text_on_every_surface_it_sits_on() {
        for p in BOTH {
            for (surface, fill) in marked_surfaces(p) {
                assert_text(
                    &format!("{:?} success/{surface}", p.appearance),
                    p.success,
                    fill,
                );
            }
            assert_text(
                &format!("{:?} success/inset0", p.appearance),
                p.success,
                p.inset0,
            );
        }
    }

    #[test]
    fn the_focus_ring_clears_three_to_one_on_l0_and_l1() {
        for p in BOTH {
            assert!(ratio(p.accent, p.ground) >= 3.0, "{:?} L0", p.appearance);
            assert!(ratio(p.accent, p.card) >= 3.0, "{:?} L1", p.appearance);
            // The quiet action chips and outlined status chips need a visible 1 pt border.
            assert!(
                ratio(p.outline, p.ground) >= 1.8,
                "{:?} outline",
                p.appearance
            );
        }
    }

    #[test]
    fn the_star_glyph_rule_holds() {
        // Light: the glyph colour is a glyph-only colour (3:1 non-text, under 4.5:1 on
        // L0), and amber text uses the darker star-text colour instead.
        let glyph = ratio(LIGHT.star, LIGHT.ground);
        assert!(glyph >= 3.0, "glyph is below 3:1 on L0: {glyph:.2}");
        assert!(
            glyph < 4.5,
            "glyph colour would be fine as text: {glyph:.2}"
        );
        assert_ne!(LIGHT.star, LIGHT.star_text);
        assert!(ratio(LIGHT.star_text, LIGHT.ground) >= 4.5);
        assert!(ratio(LIGHT.star, LIGHT.card) >= 3.0);
        assert!(ratio(LIGHT.star, LIGHT.focus_tint) >= 3.0);
        // The lamp is a fill, not text: it need only be a clear 3:1 shape on the dark
        // ground, and carries dark text in both appearances.
        assert!(ratio(DARK.lamp, DARK.ground) >= 3.0);
        assert_eq!(LIGHT.on_lamp, LIGHT.text);
        // Dark: one amber works for both the glyph and the text.
        assert_eq!(DARK.star, DARK.star_text);
        assert!(ratio(DARK.star, DARK.ground) >= 4.5);
        assert!(ratio(DARK.star, DARK.focus_tint) >= 4.5);
    }

    #[test]
    fn dark_muted_and_accent_pass_on_the_opaque_selected_tint() {
        // The selected tint is an opaque token (#232529), so these ratios do not depend
        // on the surface under it. Selected rows are still drawn on L1 by convention.
        assert!(ratio(DARK.muted, DARK.raised) >= 4.5);
        assert!((ratio(DARK.muted, DARK.selected) - 5.58).abs() < 0.01);
        assert!(ratio(DARK.accent, DARK.selected) >= 4.5);
    }

    #[test]
    fn palette_follows_the_appearance() {
        assert_eq!(palette(Appearance::Light).ground, Rgb(0xF5_F3EE));
        assert_eq!(palette(Appearance::Dark).ground, Rgb(0x11_1214));
        assert_eq!(Appearance::default(), Appearance::Light);
    }

    #[test]
    fn surface_steps_lift_in_dark_and_stay_white_in_light() {
        assert_eq!(LIGHT.surface(Level::L1), Rgb(0xFF_FFFF));
        assert_eq!(LIGHT.surface(Level::L3), Rgb(0xFF_FFFF));
        let lum = |level| DARK.surface(level).luminance();
        assert!(lum(Level::L0) < lum(Level::L1));
        assert!(lum(Level::L1) < lum(Level::L2));
        assert!(lum(Level::L2) < lum(Level::L3));
    }

    #[test]
    fn shadow_layers_match_the_board() {
        // The board is ruled, not floating: E1 and Ep are a single hairline of shadow.
        assert_eq!(LIGHT.shadow_layers(Elevation::E1).len(), 1);
        assert_eq!(LIGHT.shadow_layers(Elevation::E2).len(), 3);
        assert_eq!(LIGHT.shadow_layers(Elevation::E3).len(), 3);
        assert_eq!(LIGHT.shadow_layers(Elevation::Ep).len(), 1);
        assert_eq!(
            LIGHT.shadow_layers(Elevation::E2).get(2),
            Some(&layer(16.0, 40.0, -12.0, 0.10))
        );
        assert_eq!(
            DARK.shadow_layers(Elevation::E3).get(2),
            Some(&layer(40.0, 96.0, -24.0, 0.50))
        );
        assert_eq!(
            DARK.shadow_layers(Elevation::Ep).first(),
            Some(&layer(1.0, 1.0, 0.0, 0.24))
        );
        assert_eq!(LIGHT.shadow, Rgb(0x11_1214));
        assert_eq!(DARK.shadow, Rgb(0x00_0000));
    }

    #[test]
    fn dark_lifts_by_tone_so_its_shadows_are_darker_than_lights() {
        for elevation in [Elevation::E1, Elevation::E2, Elevation::E3, Elevation::Ep] {
            let light: f32 = LIGHT.shadow_layers(elevation).iter().map(|l| l.alpha).sum();
            let dark: f32 = DARK.shadow_layers(elevation).iter().map(|l| l.alpha).sum();
            assert!(dark > light, "{elevation:?}");
        }
    }

    #[test]
    fn the_inner_highlight_is_dark_only() {
        for level in [Level::L0, Level::L1, Level::L2, Level::L3] {
            assert_eq!(LIGHT.highlight_alpha(level), None);
        }
        assert_eq!(DARK.highlight_alpha(Level::L0), None);
        assert_eq!(DARK.highlight_alpha(Level::L1), Some(0.04));
        assert_eq!(DARK.highlight_alpha(Level::L2), Some(0.05));
        assert_eq!(DARK.highlight_alpha(Level::L3), Some(0.06));
    }

    #[test]
    fn state_fills_follow_the_board() {
        assert_eq!(LIGHT.hover_fill(Level::L1), Rgb(0xF8_F6F2));
        assert_eq!(LIGHT.hover_fill(Level::L0), Rgb(0xED_EAE3));
        assert_eq!(DARK.hover_fill(Level::L1), Rgb(0x1D_1E22));
        assert_eq!(DARK.hover_fill(Level::L0), Rgb(0x17_181B));
        assert_eq!(LIGHT.pressed_fill(Level::L1), Rgb(0xF0_EDE7));
        assert_eq!(LIGHT.pressed_fill(Level::L0), Rgb(0xE5_E2DA));
        assert_eq!(DARK.pressed_fill(Level::L1), Rgb(0x14_1518));
        assert_eq!(DARK.pressed_fill(Level::L0), Rgb(0x0E_0F10));
        assert_eq!(DARK.disabled, Rgb(0x5B_5D61));
        assert_eq!(LIGHT.disabled, Rgb(0x8E_9094));
    }

    #[test]
    fn the_focus_ring_paints_the_accent_first_then_the_parent_gap() {
        let ring = LIGHT.focus_ring(Level::L1);
        assert_eq!(ring[0], (LIGHT.accent, 4.0));
        assert_eq!(ring[1], (LIGHT.card, 2.0));
        let ring = DARK.focus_ring(Level::L0);
        assert_eq!(ring[0], (DARK.accent, 4.0));
        assert_eq!(ring[1], (DARK.ground, 2.0));
        // Paint order: the wider accent is painted first so the narrower gap covers it.
        assert!(ring[0].1 > ring[1].1);
    }

    #[test]
    fn radii_spacing_and_type_follow_the_board() {
        assert!((radius::XS - 4.0).abs() < f32::EPSILON);
        assert!((radius::SM - 6.0).abs() < f32::EPSILON);
        assert!((radius::MD - 7.0).abs() < f32::EPSILON);
        assert!((radius::XL - 8.0).abs() < f32::EPSILON);
        assert!((radius::XL2 - 12.0).abs() < f32::EPSILON);
        assert_eq!(SPACING.len(), 10);
        assert!((SPACING[9] - 56.0).abs() < f32::EPSILON);
        assert_eq!(ty::DISPLAY.weight, 600);
        assert!((ty::DISPLAY.size - 52.0).abs() < f32::EPSILON);
        assert!((ty::DISPLAY.line - 56.0).abs() < f32::EPSILON);
        assert_eq!(ty::BODY.family, font::SANS);
        assert_eq!(ty::TITLE.family, font::SERIF);
        assert!((ty::KEY.size - 11.0).abs() < f32::EPSILON);
    }

    #[test]
    fn tracking_follows_the_token_values() {
        assert!((ty::DISPLAY.tracking_em + 0.02).abs() < f32::EPSILON);
        assert!((ty::HEADING.tracking_em + 0.01).abs() < f32::EPSILON);
        assert!((ty::CAPS.tracking_em - 0.08).abs() < f32::EPSILON);
        assert!((ty::BOARD.tracking_em + 0.015).abs() < f32::EPSILON);
        assert!((ty::COLUMN.tracking_em - 0.14).abs() < f32::EPSILON);
        assert_eq!(ty::BOARD.family, font::SANS);
        assert_eq!(ty::COLUMN.weight, 700);
        for plain in [
            ty::SECTION,
            ty::TITLE,
            ty::BODY,
            ty::LABEL,
            ty::META,
            ty::KEY,
        ] {
            assert!(plain.tracking_em.abs() < f32::EPSILON);
        }
    }

    #[test]
    fn the_reader_line_height_factor_is_the_board_value() {
        assert!((layout::READER_LINE_HEIGHT_FACTOR - 1.62).abs() < f32::EPSILON);
    }
}
