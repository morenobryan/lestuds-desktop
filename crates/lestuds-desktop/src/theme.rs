//! The Harbor theme: colour, shadow, radius, spacing and type tokens.
//!
//! The values come from `docs/superpowers/specs/2026-12-02-lestuds-m8-harbor-tokens.md`
//! (the "Depth & tokens" board). This module is pure: no I/O and no GPUI types, so the
//! token lookups and the WCAG contrast rules are unit-testable on any platform. The
//! native shell converts these values into GPUI colours and box shadows.
//!
//! Depth rule: surfaces never carry borders. Depth comes from same-hue surface steps,
//! layered low-alpha shadows, darker inset fills, spacing and type weight.

/// The system appearance the theme follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    /// The light Harbor palette.
    #[default]
    Light,
    /// The dark Harbor palette.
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
    /// Hairline on L1 (used only on the palette input line).
    pub hairline: Rgb,
    /// Hairline on L0 (used only on the "Other lanes" divider).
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
    /// Article medium.
    pub article: Rgb,
    /// Video medium.
    pub video: Rgb,
    /// Paper medium.
    pub paper: Rgb,
    /// Book medium.
    pub book: Rgb,
    /// Project medium.
    pub project: Rgb,
    /// Selected tint.
    pub selected: Rgb,
    /// Focus-lane tint.
    pub focus_tint: Rgb,
    /// Success tint.
    pub success_tint: Rgb,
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
    e1: &'static [ShadowLayer],
    e2: &'static [ShadowLayer],
    e3: &'static [ShadowLayer],
    ep: &'static [ShadowLayer],
    /// Alpha of the white inner highlight on L1, L2 and L3; `None` in light.
    highlights: Option<[f32; 3]>,
}

const LIGHT_E1: &[ShadowLayer] = &[layer(1.0, 2.0, 0.0, 0.04), layer(2.0, 8.0, 0.0, 0.04)];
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
const LIGHT_EP: &[ShadowLayer] = &[layer(1.0, 2.0, 0.0, 0.08), layer(2.0, 6.0, -1.0, 0.06)];

const DARK_E1: &[ShadowLayer] = &[layer(1.0, 2.0, 0.0, 0.20), layer(2.0, 8.0, 0.0, 0.14)];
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
const DARK_EP: &[ShadowLayer] = &[layer(1.0, 2.0, 0.0, 0.30), layer(2.0, 6.0, -1.0, 0.20)];

/// The light Harbor palette.
pub const LIGHT: Palette = Palette {
    appearance: Appearance::Light,
    ground: Rgb(0xF3_F6FA),
    card: Rgb(0xFF_FFFF),
    raised: Rgb(0xFF_FFFF),
    overlay: Rgb(0xFF_FFFF),
    inset0: Rgb(0xE8_EDF4),
    inset1: Rgb(0xEE_F2F7),
    hairline: Rgb(0xE3_E8EF),
    hairline_ground: Rgb(0xE1_E7EF),
    text: Rgb(0x14_202E),
    muted: Rgb(0x56_6475),
    accent: Rgb(0x1D_5FD1),
    on_accent: Rgb(0xFF_FFFF),
    star: Rgb(0xB2_5E00),
    star_text: Rgb(0x9A_5200),
    success: Rgb(0x1E_7B3A),
    danger: Rgb(0xB3_261E),
    article: Rgb(0x25_63B8),
    video: Rgb(0xB4_235A),
    paper: Rgb(0x6A_3FB5),
    book: Rgb(0x9A_5200),
    project: Rgb(0x0F_7A5C),
    selected: Rgb(0xEB_F1FB),
    focus_tint: Rgb(0xF6_ECE0),
    success_tint: Rgb(0xE8_F2EB),
    key_on_accent: Rgb(0x1A_51B1),
    key_on_accent_text: Rgb(0xFF_FFFF),
    disabled: Rgb(0x87_92A0),
    hover_l1: Rgb(0xF6_F8FB),
    hover_l0: Rgb(0xEB_EFF5),
    pressed_l1: Rgb(0xED_F1F6),
    pressed_l0: Rgb(0xE3_E9F1),
    shadow: Rgb(0x14_202E),
    scrim: Rgba {
        rgb: Rgb(0x14_202E),
        alpha: 0.16,
    },
    e1: LIGHT_E1,
    e2: LIGHT_E2,
    e3: LIGHT_E3,
    ep: LIGHT_EP,
    highlights: None,
};

/// The dark Harbor palette.
pub const DARK: Palette = Palette {
    appearance: Appearance::Dark,
    ground: Rgb(0x0F_1722),
    card: Rgb(0x18_2233),
    raised: Rgb(0x1F_2B3F),
    overlay: Rgb(0x26_344B),
    inset0: Rgb(0x0B_121C),
    inset1: Rgb(0x12_1B29),
    hairline: Rgb(0x22_2E42),
    hairline_ground: Rgb(0x1A_2433),
    text: Rgb(0xE8_EEF6),
    muted: Rgb(0x9A_A8BA),
    accent: Rgb(0x6E_A2FF),
    on_accent: Rgb(0x0B_1220),
    star: Rgb(0xFF_B84D),
    star_text: Rgb(0xFF_B84D),
    success: Rgb(0x6F_D58A),
    danger: Rgb(0xFF_8A80),
    article: Rgb(0x7F_B0FF),
    video: Rgb(0xFF_8FB8),
    paper: Rgb(0xB9_A0FF),
    book: Rgb(0xFF_B766),
    project: Rgb(0x5F_D8B0),
    selected: Rgb(0x26_3654),
    focus_tint: Rgb(0x31_2E28),
    success_tint: Rgb(0x24_3B3F),
    key_on_accent: Rgb(0x60_8EE0),
    key_on_accent_text: Rgb(0x0B_1220),
    disabled: Rgb(0x5B_6778),
    hover_l1: Rgb(0x1D_283A),
    hover_l0: Rgb(0x15_1E2B),
    pressed_l1: Rgb(0x14_1D2B),
    pressed_l0: Rgb(0x0C_131D),
    shadow: Rgb(0x00_0000),
    scrim: Rgba {
        rgb: Rgb(0x00_0000),
        alpha: 0.45,
    },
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

    /// The colour of a medium's caps tag.
    #[must_use]
    pub const fn medium(&self, medium: MediumColour) -> Rgb {
        match medium {
            MediumColour::Article => self.article,
            MediumColour::Video => self.video,
            MediumColour::Paper => self.paper,
            MediumColour::Book => self.book,
            MediumColour::Project => self.project,
        }
    }
}

/// The five medium colour roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediumColour {
    /// Article.
    Article,
    /// Video.
    Video,
    /// Paper.
    Paper,
    /// Book.
    Book,
    /// Project.
    Project,
}

/// Radii in px.
pub mod radius {
    /// Key hint.
    pub const XS: f32 = 5.0;
    /// Title-bar tab, field, search.
    pub const SM: f32 = 8.0;
    /// Row, menu item.
    pub const MD: f32 = 10.0;
    /// Lane tab, preview inset.
    pub const LG: f32 = 12.0;
    /// Panel, popover, palette.
    pub const XL: f32 = 16.0;
    /// Hero card, reader sheet.
    pub const XL2: f32 = 20.0;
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
}

/// Layout constants shared with the `SwiftUI` front end (ruling R13).
///
/// They are emitted into the generated `Theme.swift`, so Rust stays the one source.
pub mod layout {
    /// The reader shows its side columns from this window width.
    pub const READER_SIDE_COLUMNS_MIN: f32 = 1000.0;
    /// The detail screen shows its side column from this window width.
    pub const DETAIL_SIDE_COLUMN_MIN: f32 = 900.0;
    /// The reader's line height as a multiple of its font size.
    pub const READER_LINE_HEIGHT_FACTOR: f32 = 1.62;
}

/// The font files bundled into the binary, registered at startup.
pub const FONT_FILES: [&[u8]; 9] = [
    include_bytes!("../assets/fonts/Newsreader-400.ttf"),
    include_bytes!("../assets/fonts/Newsreader-500.ttf"),
    include_bytes!("../assets/fonts/Newsreader-600.ttf"),
    include_bytes!("../assets/fonts/Newsreader-Italic-400.ttf"),
    include_bytes!("../assets/fonts/Newsreader-Italic-500.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-400.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-500.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-600.ttf"),
    include_bytes!("../assets/fonts/InstrumentSans-700.ttf"),
];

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
        // Spot-check against the computed values printed on the board.
        assert!((ratio(LIGHT.text, LIGHT.ground) - 15.19).abs() < 0.02);
        assert!((ratio(LIGHT.muted, LIGHT.card) - 6.04).abs() < 0.02);
        assert!((ratio(DARK.accent, DARK.card) - 6.29).abs() < 0.02);
        assert!((ratio(LIGHT.star, LIGHT.ground) - 4.31).abs() < 0.02);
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
        }
    }

    #[test]
    fn the_lowest_medium_colour_meets_four_and_a_half_on_l1_and_the_hero() {
        for p in BOTH {
            for colour in [
                MediumColour::Article,
                MediumColour::Video,
                MediumColour::Paper,
                MediumColour::Book,
                MediumColour::Project,
            ] {
                let fg = p.medium(colour);
                assert_text(&format!("{:?} {colour:?}/L1", p.appearance), fg, p.card);
                // The hero card is L2; it is L1 in light, and a step up in dark.
                assert_text(&format!("{:?} {colour:?}/L2", p.appearance), fg, p.raised);
                // Selected rows keep text on L1 or the tint; tags sit on the tint.
                assert_text(
                    &format!("{:?} {colour:?}/selected", p.appearance),
                    fg,
                    p.selected,
                );
            }
        }
    }

    #[test]
    fn the_focus_ring_clears_three_to_one_on_l0_and_l1() {
        for p in BOTH {
            assert!(ratio(p.accent, p.ground) >= 3.0, "{:?} L0", p.appearance);
            assert!(ratio(p.accent, p.card) >= 3.0, "{:?} L1", p.appearance);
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
        // Dark: one amber works for both the glyph and the text.
        assert_eq!(DARK.star, DARK.star_text);
        assert!(ratio(DARK.star, DARK.ground) >= 4.5);
        assert!(ratio(DARK.star, DARK.focus_tint) >= 4.5);
    }

    #[test]
    fn dark_muted_and_accent_pass_on_the_opaque_selected_tint() {
        // The selected tint is an opaque token (#263654), so these ratios do not depend
        // on the surface under it. Selected rows are still drawn on L1 by convention.
        assert!(ratio(DARK.muted, DARK.raised) >= 4.5);
        assert!((ratio(DARK.muted, DARK.selected) - 5.00).abs() < 0.01);
        assert!((ratio(DARK.accent, DARK.selected) - 4.76).abs() < 0.01);
    }

    #[test]
    fn palette_follows_the_appearance() {
        assert_eq!(palette(Appearance::Light).ground, Rgb(0xF3_F6FA));
        assert_eq!(palette(Appearance::Dark).ground, Rgb(0x0F_1722));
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
        assert_eq!(LIGHT.shadow_layers(Elevation::E1).len(), 2);
        assert_eq!(LIGHT.shadow_layers(Elevation::E2).len(), 3);
        assert_eq!(LIGHT.shadow_layers(Elevation::E3).len(), 3);
        assert_eq!(LIGHT.shadow_layers(Elevation::Ep).len(), 2);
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
            Some(&layer(1.0, 2.0, 0.0, 0.30))
        );
        assert_eq!(LIGHT.shadow, Rgb(0x14_202E));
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
        assert_eq!(LIGHT.hover_fill(Level::L1), Rgb(0xF6_F8FB));
        assert_eq!(LIGHT.hover_fill(Level::L0), Rgb(0xEB_EFF5));
        assert_eq!(DARK.hover_fill(Level::L1), Rgb(0x1D_283A));
        assert_eq!(DARK.hover_fill(Level::L0), Rgb(0x15_1E2B));
        assert_eq!(LIGHT.pressed_fill(Level::L1), Rgb(0xED_F1F6));
        assert_eq!(LIGHT.pressed_fill(Level::L0), Rgb(0xE3_E9F1));
        assert_eq!(DARK.pressed_fill(Level::L1), Rgb(0x14_1D2B));
        assert_eq!(DARK.pressed_fill(Level::L0), Rgb(0x0C_131D));
        assert_eq!(DARK.disabled, Rgb(0x5B_6778));
        assert_eq!(LIGHT.disabled, Rgb(0x87_92A0));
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
        assert!((radius::XS - 5.0).abs() < f32::EPSILON);
        assert!((radius::XL2 - 20.0).abs() < f32::EPSILON);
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
    fn the_bundled_fonts_are_truetype_files() {
        for bytes in FONT_FILES {
            assert!(bytes.len() > 10_000);
            assert_eq!(bytes.get(..4), Some(&[0x00, 0x01, 0x00, 0x00][..]));
        }
    }

    #[test]
    fn tracking_follows_the_token_values() {
        assert!((ty::DISPLAY.tracking_em + 0.02).abs() < f32::EPSILON);
        assert!((ty::HEADING.tracking_em + 0.01).abs() < f32::EPSILON);
        assert!((ty::CAPS.tracking_em - 0.08).abs() < f32::EPSILON);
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
