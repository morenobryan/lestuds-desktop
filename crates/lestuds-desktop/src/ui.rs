//! The Harbor kit: the small styled building blocks every screen is made from.
//!
//! Everything here reads colours, shadows, radii and type from [`crate::theme`]; no
//! screen hard-codes a colour. Depth follows the board's rule: no borders, only tone,
//! layered shadows, inset fills and spacing. Focus is a ring drawn as a shadow.

use gpui::prelude::*;
use gpui::{
    div, point, px, AnyElement, App, BoxShadow, Context, Div, ElementId, FontWeight, Global, Hsla,
    SharedString, Stateful, WindowAppearance,
};
use lestuds_desktop::theme::{self, Appearance, Elevation, Level, Palette, Rgb, ShadowLayer};

use crate::Shell;

/// The appearance every view renders with; updated when the system theme changes.
#[derive(Debug, Clone, Copy)]
pub struct ThemeGlobal(pub Appearance);

impl Global for ThemeGlobal {}

/// Map the platform appearance onto the theme's two palettes.
#[must_use]
pub const fn appearance_of(appearance: WindowAppearance) -> Appearance {
    match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => Appearance::Light,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
    }
}

/// The current palette; light until the first window installs the global.
#[must_use]
pub fn palette(cx: &App) -> &'static Palette {
    theme::palette(
        cx.try_global::<ThemeGlobal>()
            .map_or(Appearance::Light, |global| global.0),
    )
}

/// An opaque theme colour as a GPUI colour.
#[must_use]
pub fn col(colour: Rgb) -> Hsla {
    Hsla::from(gpui::rgb(colour.0))
}

/// A theme colour at a given alpha.
#[must_use]
pub fn col_a(colour: Rgb, alpha: f32) -> Hsla {
    col(colour).opacity(alpha)
}

fn box_shadow(colour: Hsla, layer: &ShadowLayer) -> BoxShadow {
    BoxShadow {
        color: colour.opacity(layer.alpha),
        offset: point(px(0.0), px(layer.y)),
        blur_radius: px(layer.blur),
        spread_radius: px(layer.spread),
    }
}

/// The layered shadows of an elevation.
#[must_use]
pub fn shadows(p: &Palette, elevation: Elevation) -> Vec<BoxShadow> {
    let colour = col(p.shadow);
    p.shadow_layers(elevation)
        .iter()
        .map(|layer| box_shadow(colour, layer))
        .collect()
}

/// The focus ring around a control that sits on `parent`: a parent-coloured gap,
/// then an accent ring, both drawn as zero-blur shadows.
#[must_use]
pub fn ring(p: &Palette, parent: Level) -> Vec<BoxShadow> {
    p.focus_ring(parent)
        .into_iter()
        .map(|(colour, spread)| BoxShadow {
            color: col(colour),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(spread),
        })
        .collect()
}

/// A focus ring when `focused`, otherwise the element's resting shadows.
#[must_use]
pub fn ring_or(
    p: &Palette,
    parent: Level,
    focused: bool,
    resting: Vec<BoxShadow>,
) -> Vec<BoxShadow> {
    if focused {
        ring(p, parent)
    } else {
        resting
    }
}

/// Set a theme type style: family, weight, size and line height.
pub trait TypeExt: Styled + Sized {
    /// Apply a [`theme::TypeStyle`].
    fn ty(self, style: theme::TypeStyle) -> Self {
        self.font_family(style.family)
            .font_weight(FontWeight(f32::from(style.weight)))
            .text_size(px(style.size))
            .line_height(px(style.line))
    }
}

impl<T: Styled + Sized> TypeExt for T {}

/// The dark inner highlight: a 1 px strip along the top edge, clipped by the card's
/// rounded corners. GPUI has no inset shadow, so this stands in for it (light has none).
fn highlight(p: &Palette, level: Level) -> Option<Div> {
    let alpha = p.highlight_alpha(level)?;
    Some(
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(1.0))
            .bg(Hsla::white().opacity(alpha)),
    )
}

/// A surface at a level: fill, radius, shadows, and the dark highlight strip.
fn surface(p: &Palette, level: Level, elevation: Elevation, corner: f32) -> Div {
    let mut element = div()
        .relative()
        .overflow_hidden()
        .bg(col(p.surface(level)))
        .rounded(px(corner))
        .shadow(shadows(p, elevation));
    if let Some(strip) = highlight(p, level) {
        element = element.child(strip);
    }
    element
}

/// A panel: L1, e1, radius xl.
#[must_use]
pub fn panel(p: &Palette) -> Div {
    surface(p, Level::L1, Elevation::E1, theme::radius::XL)
}

/// The hero or reader sheet: e2, radius 2xl; L2 in dark, L1 in light.
#[must_use]
pub fn hero(p: &Palette) -> Div {
    let level = match p.appearance {
        Appearance::Light => Level::L1,
        Appearance::Dark => Level::L2,
    };
    surface(p, level, Elevation::E2, theme::radius::XL2)
}

/// An overlay (palette, popover): L3, e3, radius xl.
#[must_use]
pub fn overlay(p: &Palette) -> Div {
    surface(p, Level::L3, Elevation::E3, theme::radius::XL)
}

/// The kinds of key hint chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipKind {
    /// On the ground: the inset-on-L0 fill.
    Ground,
    /// On a card, a field or a popover: the inset-on-L1 fill.
    Card,
    /// On a secondary button: filled with the card colour.
    Filled,
    /// On an accent button.
    OnAccent,
}

/// A filled key hint chip. Never outlined.
#[must_use]
pub fn key_chip(p: &Palette, label: impl Into<SharedString>, kind: ChipKind) -> Div {
    let (fill, text) = match kind {
        ChipKind::Ground => (p.inset0, p.muted),
        ChipKind::Card => (p.inset1, p.muted),
        ChipKind::Filled => (p.card, p.muted),
        ChipKind::OnAccent => (p.key_on_accent, p.key_on_accent_text),
    };
    div()
        .ty(theme::ty::KEY)
        .px(px(6.0))
        .rounded(px(theme::radius::XS))
        .bg(col(fill))
        .text_color(col(text))
        .child(label.into())
}

/// An all-caps tag line: 12/700 with the given colour.
#[must_use]
pub fn caps(label: impl Into<SharedString>, colour: Hsla) -> Div {
    div()
        .ty(theme::ty::CAPS)
        .text_color(colour)
        .child(label.into())
}

/// The kinds of pill button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The accent call to action.
    Primary,
    /// The inset-filled secondary button.
    Secondary,
    /// Text only, in the danger colour.
    Danger,
}

/// A pill button with an optional key hint. The caller attaches `on_click`.
#[must_use]
pub fn pill_button(
    p: &Palette,
    kind: ButtonKind,
    small: bool,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    key: Option<&'static str>,
) -> Stateful<Div> {
    let height = if small { 36.0 } else { 46.0 };
    let pad = if small { 16.0 } else { 22.0 };
    let mut button = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .h(px(height))
        .px(px(pad))
        .rounded(px(height / 2.0))
        .ty(if small {
            theme::ty::LABEL
        } else {
            theme::TypeStyle {
                size: 15.0,
                line: 22.0,
                ..theme::ty::LABEL
            }
        })
        .cursor_pointer();
    let chip = match kind {
        ButtonKind::Primary => {
            button = button
                .bg(col(p.accent))
                .text_color(col(p.on_accent))
                .font_weight(FontWeight::BOLD)
                .shadow(shadows(p, Elevation::Ep))
                .active(|style| style.bg(col(p.key_on_accent)).shadow_none());
            ChipKind::OnAccent
        }
        ButtonKind::Secondary => {
            button = button
                .bg(col(p.inset1))
                .text_color(col(p.text))
                .hover(|style| style.bg(col(p.hover_fill(Level::L1))))
                .active(|style| style.bg(col(p.pressed_fill(Level::L1))));
            ChipKind::Filled
        }
        ButtonKind::Danger => {
            button = button
                .text_color(col(p.danger))
                .hover(|style| style.bg(col(p.hover_fill(Level::L1))))
                .active(|style| style.bg(col(p.pressed_fill(Level::L1))));
            ChipKind::Card
        }
    };
    button = button.child(label.into());
    if let Some(key) = key {
        button = button.child(key_chip(p, key, chip));
    }
    button
}

/// The secondary small pill button used for row and card actions.
pub fn action_button<F>(
    label: impl Into<SharedString>,
    id: impl Into<SharedString>,
    cx: &Context<Shell>,
    handler: F,
) -> AnyElement
where
    F: Fn(&mut Shell, &mut Context<Shell>) + 'static,
{
    let p = palette(cx);
    pill_button(
        p,
        ButtonKind::Secondary,
        true,
        ElementId::from(id.into()),
        label,
        None,
    )
    .on_click(cx.listener(move |this, _, _, cx| {
        handler(this, cx);
        cx.notify();
    }))
    .into_any_element()
}

/// The track a segmented control sits in.
#[must_use]
pub fn seg_track(p: &Palette, small: bool, on_card: bool) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(if small { 18.0 } else { 22.0 }))
        .bg(col(if on_card { p.inset1 } else { p.inset0 }))
}

/// One segment: the active one is a raised pill with the `ep` shadow.
#[must_use]
pub fn segment(
    p: &Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    small: bool,
) -> Stateful<Div> {
    let height = if small { 30.0 } else { 36.0 };
    let element = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(height))
        .min_w(px(if small { 40.0 } else { 50.0 }))
        .px(px(if small { 12.0 } else { 15.0 }))
        .rounded(px(height / 2.0))
        .ty(if small {
            theme::TypeStyle {
                size: 13.0,
                line: 18.0,
                ..theme::ty::LABEL
            }
        } else {
            theme::ty::LABEL
        })
        .cursor_pointer();
    if active {
        element
            .bg(col(p.raised))
            .text_color(col(p.text))
            .shadow(shadows(p, Elevation::Ep))
            .child(label.into())
    } else {
        element
            .text_color(col(p.muted))
            .hover(|style| style.text_color(col(p.text)))
            .child(label.into())
    }
}

/// A title-bar nav tab with an optional count.
#[must_use]
pub fn nav_tab(
    p: &Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    count: Option<usize>,
    active: bool,
) -> Stateful<Div> {
    let mut tab = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(12.0))
        .rounded(px(theme::radius::SM))
        .ty(theme::ty::LABEL)
        .cursor_pointer();
    tab = if active {
        tab.bg(col(p.raised))
            .text_color(col(p.text))
            .shadow(shadows(p, Elevation::Ep))
    } else {
        tab.text_color(col(p.muted))
            .hover(|style| style.bg(col(p.hover_fill(Level::L0))))
            .active(|style| style.bg(col(p.pressed_fill(Level::L0))))
    };
    tab = tab.child(label.into());
    if let Some(count) = count {
        tab = tab.child(
            div()
                .ty(theme::ty::KEY)
                .px(px(6.0))
                .rounded(px(9.0))
                .bg(col(if active { p.inset1 } else { p.inset0 }))
                .text_color(col(p.muted))
                .child(count.to_string()),
        );
    }
    tab
}

/// A selectable list row. Selection is a tint on L1; hover is a fill only.
#[must_use]
pub fn list_row(p: &Palette, id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let row = div().id(id).rounded(px(theme::radius::MD)).cursor_pointer();
    if selected {
        row.bg(col(p.selected))
    } else {
        row.hover(|style| style.bg(col(p.hover_fill(Level::L1))))
            .active(|style| style.bg(col(p.pressed_fill(Level::L1))))
    }
}

/// A status chip such as "queued" or "reading".
#[must_use]
pub fn status_chip(
    p: &Palette,
    label: impl Into<SharedString>,
    reading: bool,
    on_selected: bool,
) -> Div {
    let (fill, text) = if reading {
        (if on_selected { p.card } else { p.selected }, p.accent)
    } else {
        (if on_selected { p.card } else { p.inset1 }, p.muted)
    };
    div()
        .ty(theme::TypeStyle {
            size: 12.0,
            line: 20.0,
            ..theme::ty::LABEL
        })
        .px(px(9.0))
        .rounded(px(10.0))
        .bg(col(fill))
        .text_color(col(text))
        .child(label.into())
}

/// A thin progress bar: a track in `track` and an accent fill of `fraction`.
#[must_use]
pub fn bar(p: &Palette, width: Option<f32>, height: f32, fraction: f32, track: Rgb) -> Div {
    let fraction = fraction.clamp(0.0, 1.0);
    let mut track_div = div()
        .h(px(height))
        .rounded(px(height / 2.0))
        .bg(col(track))
        .overflow_hidden()
        .flex_none();
    track_div = match width {
        Some(width) => track_div.w(px(width)),
        None => track_div.w_full(),
    };
    track_div.child(
        div()
            .h(px(height))
            .w(gpui::relative(fraction))
            .rounded(px(height / 2.0))
            .bg(col(p.accent)),
    )
}

/// A text field box: inset fill, radius sm, with a focus ring when active.
#[must_use]
pub fn field_box(p: &Palette, parent: Level, focused: bool) -> Div {
    div()
        .flex()
        .items_center()
        .min_h(px(40.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(theme::radius::SM))
        .bg(col(p.inset1))
        .ty(theme::TypeStyle {
            weight: 500,
            size: 15.0,
            line: 22.0,
            ..theme::ty::BODY
        })
        .text_color(col(p.text))
        .shadow(ring_or(p, parent, focused, Vec::new()))
}

/// A notice banner tinted by role, in place of the old hard-coloured strips.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Neutral information.
    Info,
    /// Something went wrong.
    Error,
    /// Something succeeded.
    Success,
}

/// A rounded banner: a tint fill with text in the role colour, no border.
#[must_use]
pub fn banner(p: &Palette, tone: Tone, message: impl Into<SharedString>) -> Div {
    let (fill, text) = match tone {
        Tone::Info => (p.focus_tint, p.star_text),
        Tone::Error => (p.inset1, p.danger),
        Tone::Success => (p.success_tint, p.success),
    };
    div()
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(theme::radius::MD))
        .bg(col(fill))
        .text_color(col(text))
        .ty(theme::ty::META)
        .child(message.into())
}

/// The muted hint line shown under a screen.
#[must_use]
pub fn hint_line(p: &Palette, keys: &[&str]) -> Div {
    let mut line = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_center()
        .gap_x(px(22.0))
        .gap_y(px(4.0))
        .py(px(10.0))
        .ty(theme::TypeStyle {
            weight: 400,
            size: 12.0,
            line: 18.0,
            ..theme::ty::META
        })
        .text_color(col(p.muted));
    for key in keys {
        line = line.child((*key).to_owned());
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_appearances_map_onto_the_two_palettes() {
        assert_eq!(appearance_of(WindowAppearance::Light), Appearance::Light);
        assert_eq!(
            appearance_of(WindowAppearance::VibrantLight),
            Appearance::Light
        );
        assert_eq!(appearance_of(WindowAppearance::Dark), Appearance::Dark);
        assert_eq!(
            appearance_of(WindowAppearance::VibrantDark),
            Appearance::Dark
        );
    }

    #[test]
    fn shadows_carry_every_layer_in_paint_order() {
        let layers = shadows(&theme::LIGHT, Elevation::E2);
        assert_eq!(layers.len(), 3);
        assert_eq!(
            layers.last().map(|last| f32::from(last.offset.y)),
            Some(16.0)
        );
        assert_eq!(
            layers.last().map(|last| f32::from(last.spread_radius)),
            Some(-12.0)
        );
    }

    #[test]
    fn the_focus_ring_is_two_zero_blur_layers() {
        let layers = ring(&theme::DARK, Level::L1);
        assert_eq!(layers.len(), 2);
        assert!(layers
            .iter()
            .all(|layer| f32::from(layer.blur_radius).abs() < f32::EPSILON));
        let spreads: Vec<f32> = layers.iter().map(|l| f32::from(l.spread_radius)).collect();
        assert_eq!(spreads, vec![2.0, 4.0]);
        assert_eq!(ring_or(&theme::DARK, Level::L1, false, Vec::new()).len(), 0);
        assert_eq!(ring_or(&theme::DARK, Level::L1, true, Vec::new()).len(), 2);
    }
}
