// The Departure Board kit in SwiftUI: surfaces, buttons, segments, chips, rows, bars, fields,
// banners. Mirrors crates/lestuds-desktop/src/ui.rs one function at a time. Shadows use
// the inset-caster method only (spike finding 2).
import AppKit
import SwiftUI

// MARK: - Layered shadows

/// CSS blur radius is twice the Gaussian sigma; SwiftUI takes roughly sigma.
private func radius(_ blur: CGFloat) -> CGFloat { blur / 2 }

/// The shadows of an elevation, drawn behind a rounded rect of `corner` radius. Each token
/// layer is cast by a hidden shape grown by its spread (negative shrinks it behind the
/// opaque surface), because SwiftUI's `.shadow` has no spread.
struct ShadowStack: View {
    let elevation: Elevation
    let corner: CGFloat
    @Environment(\.palette) private var p

    var body: some View {
        let colour = Color(hex: p.shadow)
        ZStack {
            ForEach(Array(p.layers(elevation).enumerated()), id: \.offset) { _, layer in
                RoundedRectangle(cornerRadius: max(corner + layer.spread, 0))
                    .fill(Color(hex: p.surface(.l1)))
                    .padding(-layer.spread)
                    .shadow(color: colour.opacity(layer.alpha), radius: radius(layer.blur), x: 0, y: layer.y)
            }
        }
    }
}

// MARK: - Surfaces

/// A surface at a level: fill, radius, layered shadows and the dark inner highlight
/// (`inset 0 1 0`, a real inner shadow in SwiftUI).
struct SurfaceBackground: View {
    let level: Level
    let elevation: Elevation?
    let corner: CGFloat
    @Environment(\.palette) private var p

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: corner)
        let fill = Color(hex: p.surface(level))
        ZStack {
            if let elevation { ShadowStack(elevation: elevation, corner: corner) }
            if let alpha = p.highlight(level) {
                shape.fill(fill.shadow(.inner(color: .white.opacity(alpha), radius: 0, x: 0, y: 1)))
            } else {
                shape.fill(fill)
            }
        }
    }
}

extension View {
    func surface(_ level: Level, _ elevation: Elevation?, corner: CGFloat) -> some View {
        background(SurfaceBackground(level: level, elevation: elevation, corner: corner))
    }

    /// Panel: L1, e1, radius xl.
    func panel() -> some View { surface(.l1, .e1, corner: Radius.xl) }
}

/// The hero card / reader sheet: e2, radius 2xl; L1 in light, L2 in dark.
struct HeroBackground: View {
    @Environment(\.palette) private var p
    var body: some View {
        SurfaceBackground(level: p.isDark ? .l2 : .l1, elevation: .e2, corner: Radius.xl2)
    }
}

/// An overlay (palette, popover): L3, e3, radius xl.
struct Overlay<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View {
        content.background(SurfaceBackground(level: .l3, elevation: .e3, corner: Radius.xl))
    }
}

// MARK: - Pressing

private struct PressedKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    /// True while the enclosing `Pressable` is held down.
    var pressed: Bool {
        get { self[PressedKey.self] }
        set { self[PressedKey.self] = newValue }
    }
}

private struct PressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.environment(\.pressed, configuration.isPressed)
    }
}

/// A button whose face reads `\.pressed`; a plain `Button` so a drag-out cancels it.
struct Pressable<Content: View>: View {
    let id: String?
    let action: () -> Void
    @ViewBuilder let content: Content

    init(id: String? = nil, action: @escaping () -> Void, @ViewBuilder content: () -> Content) {
        self.id = id
        self.action = action
        self.content = content()
    }

    var body: some View {
        Button(action: action) { content }
            .buttonStyle(PressStyle())
            .pointerStyle(.link)
            .accessibilityIdentifier(id ?? "")
    }
}

// MARK: - Small parts

enum ChipKind { case ground, card, filled, onAccent }

/// A key legend chip. 12 pt semibold with the full text colour (at least 10:1 on every chip
/// fill), a 20 pt minimum width and a hairline so the chip reads against its surface.
struct KeyChip: View {
    let label: String
    let kind: ChipKind
    @Environment(\.palette) private var p
    var body: some View {
        let (fill, text): (UInt32, UInt32) = switch kind {
        case .ground: (p.inset0, p.text)
        case .card: (p.inset1, p.text)
        case .filled: (p.inset0, p.text)
        case .onAccent: (p.keyOnAccent, p.keyOnAccentText)
        }
        let shape = RoundedRectangle(cornerRadius: Radius.xs)
        Text(label).ty(Ty.key.with(size: 12, line: 18, weight: 600))
            .foregroundStyle(Color(hex: text))
            .padding(.horizontal, 6)
            .frame(minWidth: 22)
            .background(shape.fill(Color(hex: fill)))
            .overlay(shape.strokeBorder(Color(hex: kind == .onAccent ? p.keyOnAccentText : p.text).opacity(0.18), lineWidth: 1))
            .fixedSize()
    }
}

struct Caps: View {
    let label: String
    let colour: Color
    var body: some View { Text(label).ty(Ty.caps).foregroundStyle(colour) }
}

/// The one filled pill a screen may carry: its primary action. Everything else is a
/// `TextButton` or an `IconButton`.
struct PillButton: View {
    let label: String
    var small = true
    var key: String?
    var id: String?
    /// Stretch across the container.
    var fill = false
    var action: () -> Void = {}

    var body: some View {
        Pressable(id: id, action: action) {
            PillFace(label: label, small: small, key: key, fill: fill)
        }
    }
}

struct PillFace: View {
    let label: String
    var small = true
    var key: String?
    var fill = false
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @State private var hover = false

    var body: some View {
        let height: CGFloat = small ? 32 : 46
        let style = small ? Ty.label : Ty.label.with(size: 15, line: 22)
        HStack(spacing: 10) {
            Text(label).ty(style.with(weight: 700))
            if let key { KeyChip(label: key, kind: .onAccent) }
        }
        .foregroundStyle(Color(hex: p.onAccent))
        .padding(.horizontal, small ? 14 : 22)
        .frame(maxWidth: fill ? .infinity : nil)
        .frame(height: height)
        .background {
            ZStack {
                if !pressed { ShadowStack(elevation: .ep, corner: height / 2) }
                Capsule().fill(Color(hex: pressed ? p.keyOnAccent : p.accent))
                if hover && !pressed { Capsule().fill(Color.white.opacity(0.08)) }
            }
        }
        .contentShape(Capsule())
        .onHover { hover = $0 }
    }
}

// MARK: - Quiet buttons

/// Rust's Delete button: its label is `Delete…` until armed, then `Confirm delete` in the
/// danger colour. The words and the armed state come from the view state.
struct DeleteButton: View {
    let control: DeleteControlState
    var id: String?
    var action: () -> Void = {}
    @Environment(\.palette) private var p

    var body: some View {
        TextButton(label: control.label, tone: .muted, id: id, ink: control.armed ? p.danger : nil, action: action)
    }
}

/// The line under a header or row that explains the armed confirmation.
struct DeleteConfirmLine: View {
    let text: String
    @Environment(\.palette) private var p

    var body: some View {
        Text(text).ty(Ty.meta).foregroundStyle(Color(hex: p.danger))
            .padding(.horizontal, 16).padding(.vertical, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier("delete-confirm-line")
    }
}

/// A row's Delete button with its confirmation line beneath.
struct DeleteControlView: View {
    let control: DeleteControlState
    var id: String?
    var action: () -> Void = {}
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            DeleteButton(control: control, id: id, action: action).padding(.leading, -10)
            if let line = control.confirmLine {
                Text(line).ty(Ty.meta).foregroundStyle(Color(hex: p.danger))
            }
        }
    }
}

enum TextTone { case accent, muted, text }

/// A plain text button: accent or muted words, a soft hover and pressed wash, and a
/// two-point accent ring under keyboard focus. At least 28 pt tall.
struct TextButton: View {
    let label: String
    var tone = TextTone.accent
    var key: String?
    var id: String?
    /// An explicit ink, for text on a tinted surface such as a banner.
    var ink: UInt32?
    var action: () -> Void = {}

    var body: some View {
        Pressable(id: id, action: action) { TextButtonFace(label: label, tone: tone, key: key, ink: ink) }
            .focusEffectDisabled()
    }
}

private struct TextButtonFace: View {
    let label: String
    let tone: TextTone
    let key: String?
    let ink: UInt32?
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @Environment(\.isFocused) private var focused
    @State private var hover = false

    var body: some View {
        let toned: UInt32 = switch tone {
        case .accent: p.accent
        case .muted: p.muted
        case .text: p.text
        }
        let colour = ink ?? toned
        HStack(spacing: 8) {
            Text(label).ty(Ty.label.with(weight: 600))
            if let key { KeyChip(label: key, kind: .card) }
        }
        .foregroundStyle(Color(hex: colour))
        .padding(.horizontal, 10)
        .frame(minHeight: 28)
        .fixedSize()
        .quietHighlight(hover: hover, pressed: pressed, focused: focused, corner: Radius.sm, colour: colour, ring: p.accent)
        .contentShape(RoundedRectangle(cornerRadius: Radius.sm))
        .onHover { hover = $0 }
    }
}

/// An icon-only button: an SF Symbol at one weight, 28 pt square, with a tooltip and an
/// accessible name from Rust.
struct IconButton: View {
    let symbol: String
    /// The tooltip and the VoiceOver name; copy from Rust.
    let label: String
    var tone = TextTone.muted
    var id: String?
    var action: () -> Void = {}

    var body: some View {
        Pressable(id: id, action: action) { IconButtonFace(symbol: symbol, tone: tone) }
            .focusEffectDisabled()
            .tooltip(label)
            .accessibilityLabel(label)
    }
}

// MARK: - Tooltips

/// How long the pointer rests on an icon-only control before its tooltip shows. The system
/// `.help` delay is about a second and cannot be changed, so icon controls use `tooltip(_:)`.
let tooltipDelay: Duration = .milliseconds(200)

/// A visible tooltip: its text and the bounds of the control it names.
struct TooltipRequest: Equatable {
    let text: String
    let anchor: Anchor<CGRect>
}

/// Carries the visible tooltip up to `TooltipLayer` at the root of the window.
struct TooltipKey: PreferenceKey {
    static var defaultValue: TooltipRequest? { nil }
    static func reduce(value: inout TooltipRequest?, nextValue: () -> TooltipRequest?) {
        value = nextValue() ?? value
    }
}

extension View {
    /// Name an icon-only control: after `tooltipDelay` of hover, `TooltipLayer` shows `text`
    /// under it. Clicking hides it until the pointer leaves and returns.
    func tooltip(_ text: String) -> some View { modifier(TooltipModifier(text: text)) }
}

private struct TooltipModifier: ViewModifier {
    let text: String
    @State private var shown = false
    @State private var pending: Task<Void, Never>?

    func body(content: Content) -> some View {
        content
            .onHover { inside in
                pending?.cancel()
                shown = false
                guard inside, !text.isEmpty else { return }
                pending = Task {
                    try? await Task.sleep(for: tooltipDelay)
                    if !Task.isCancelled { shown = true }
                }
            }
            .simultaneousGesture(TapGesture().onEnded {
                pending?.cancel()
                shown = false
            })
            .onDisappear {
                pending?.cancel()
                shown = false
            }
            // The anchor preference exists only while the tooltip shows: a preference that
            // every icon control publishes is reduced across the whole tree on every
            // transition. The background child keeps the control's identity stable.
            .background {
                if shown {
                    Color.clear.anchorPreference(key: TooltipKey.self, value: .bounds) { anchor in
                        TooltipRequest(text: text, anchor: anchor)
                    }
                }
            }
    }
}

/// Draws the one visible tooltip above everything, under its control and kept inside the window.
struct TooltipLayer: View {
    let request: TooltipRequest?
    @Environment(\.palette) private var p

    var body: some View {
        GeometryReader { proxy in
            if let request {
                let rect = proxy[request.anchor]
                let container = proxy.size
                let bubble = Text(request.text).ty(Ty.meta).foregroundStyle(Color(hex: p.text))
                    .lineLimit(1)
                    .fixedSize()
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.raised)))
                    .overlay(RoundedRectangle(cornerRadius: Radius.sm).strokeBorder(Color(hex: p.outline), lineWidth: 1))
                    .shadow(color: .black.opacity(0.12), radius: 6, y: 2)
                bubble
                    .alignmentGuide(.leading) { size in
                        -Self.originX(controlMidX: rect.midX, width: size.width, container: container.width)
                    }
                    .alignmentGuide(.top) { size in
                        -Self.originY(control: rect, height: size.height, container: container.height)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .transition(.opacity)
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .animation(.easeOut(duration: 0.08), value: request?.text)
    }

    /// Centre the bubble on the control, kept at least 6 pt inside the window's sides.
    nonisolated static func originX(controlMidX: CGFloat, width: CGFloat, container: CGFloat) -> CGFloat {
        let inset: CGFloat = 6
        let centred = controlMidX - width / 2
        return max(inset, min(centred, container - width - inset))
    }

    /// Sit 6 pt below the control, or above it when there is no room below.
    nonisolated static func originY(control: CGRect, height: CGFloat, container: CGFloat) -> CGFloat {
        let gap: CGFloat = 6
        let below = control.maxY + gap
        return below + height <= container ? below : max(0, control.minY - gap - height)
    }
}

private struct IconButtonFace: View {
    let symbol: String
    let tone: TextTone
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @Environment(\.isFocused) private var focused
    @State private var hover = false

    var body: some View {
        let colour: UInt32 = switch tone {
        case .accent: p.accent
        case .muted: hover ? p.text : p.muted
        case .text: p.text
        }
        Image(systemName: symbol)
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(Color(hex: colour))
            .frame(width: 28, height: 28)
            .quietHighlight(hover: hover, pressed: pressed, focused: focused, corner: Radius.sm, colour: colour, ring: p.accent)
            .contentShape(RoundedRectangle(cornerRadius: Radius.sm))
            .onHover { hover = $0 }
    }
}

extension View {
    /// The hover and pressed wash and the keyboard focus ring shared by the quiet controls.
    func quietHighlight(
        hover: Bool, pressed: Bool, focused: Bool, corner: CGFloat, colour: UInt32, ring: UInt32
    ) -> some View {
        background {
            let shape = RoundedRectangle(cornerRadius: corner)
            ZStack {
                if pressed {
                    shape.fill(Color(hex: colour).opacity(0.16))
                } else if hover {
                    shape.fill(Color(hex: colour).opacity(0.09))
                }
            }
        }
        .overlay {
            if focused { RoundedRectangle(cornerRadius: corner).strokeBorder(Color(hex: ring), lineWidth: 2) }
        }
    }
}

/// Segment sizing: GPUI's `small` flag on `seg_track`/`segment`.
struct SegSize: Sendable {
    let trackRadius, height, minWidth, horizontalPadding, labelSize, labelLine: CGFloat
    static let regular = SegSize(
        trackRadius: Radius.lg, height: 28, minWidth: 56, horizontalPadding: 12, labelSize: 14, labelLine: 20)
    static let small = SegSize(
        trackRadius: Radius.lg, height: 28, minWidth: 36, horizontalPadding: 10, labelSize: 13, labelLine: 18)
}

struct SegTrack<Content: View>: View {
    var onCard = false
    var size = SegSize.regular
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    var body: some View {
        HStack(spacing: 2) { content }
            .padding(2)
            .background(RoundedRectangle(cornerRadius: size.trackRadius).fill(Color(hex: p.inset1)))
    }
}

struct Segment: View {
    let label: String
    let active: Bool
    var size = SegSize.regular
    var id: String?
    /// The full name behind a compact label: the tooltip and the VoiceOver name.
    var help: String?
    /// Draws this kind's icon in place of the label; the label becomes the tooltip.
    var icon: Medium?
    let action: () -> Void

    var body: some View {
        let face = Pressable(id: id, action: action) {
            SegmentFace(label: label, active: active, size: size, icon: icon)
        }
        .accessibilityLabel(help ?? label)
        .accessibilityAddTraits(active ? .isSelected : [])
        if icon != nil {
            face.tooltip(help ?? label)
        } else if let help {
            // A tooltip only where Rust gave a fuller name than the visible label.
            face.help(help)
        } else {
            face
        }
    }
}

private struct SegmentFace: View {
    let label: String
    let active: Bool
    let size: SegSize
    var icon: Medium?
    @Environment(\.palette) private var p
    @State private var hover = false
    var body: some View {
        Group {
            if let icon {
                KindIcon(medium: icon, size: 16)
            } else {
                Text(label).ty(Ty.label.with(size: size.labelSize, line: size.labelLine, weight: 500))
            }
        }
            .foregroundStyle(Color(hex: active || hover ? p.text : p.muted))
            .padding(.horizontal, size.horizontalPadding)
            .frame(minWidth: size.minWidth, minHeight: size.height, maxHeight: size.height)
            .background {
                if active {
                    ZStack {
                        ShadowStack(elevation: .ep, corner: Radius.sm)
                        RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.thumb))
                    }
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: Radius.sm))
            .onHover { hover = $0 }
    }
}

/// A title-bar nav tab with an optional count.
struct NavTab: View {
    let label: String
    var count: Int?
    let active: Bool
    var id: String?
    var action: () -> Void = {}

    var body: some View {
        Pressable(id: id, action: action) { NavTabFace(label: label, count: count, active: active) }
            .focusEffectDisabled()
    }
}

private struct NavTabFace: View {
    let label: String
    let count: Int?
    let active: Bool
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @Environment(\.isFocused) private var focused
    @State private var hover = false
    var body: some View {
        HStack(spacing: 8) {
            Text(label).ty(Ty.label.with(weight: 500)).lineLimit(1).fixedSize()
            if let count {
                Text("\(count)").ty(Ty.meta.with(weight: 400)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.muted))
                    .fixedSize()
            }
        }
        .foregroundStyle(Color(hex: active ? p.text : p.muted))
        .padding(.horizontal, 14)
        .frame(height: 30)
        .background {
            let shape = RoundedRectangle(cornerRadius: Radius.md)
            if active {
                shape.fill(Color(hex: p.overlay))
            } else if pressed {
                shape.fill(Color(hex: p.pressed(.l0)))
            } else if hover {
                shape.fill(Color(hex: p.hover(.l0)))
            }
        }
        .overlay {
            if focused { RoundedRectangle(cornerRadius: Radius.md).strokeBorder(Color(hex: p.accent), lineWidth: 2) }
        }
        .contentShape(Rectangle())
        .onHover { hover = $0 }
        .fixedSize()
    }
}

struct Bar: View {
    let width: CGFloat?
    let height: CGFloat
    let fraction: Double
    let track: UInt32
    @Environment(\.palette) private var p
    var body: some View {
        Capsule().fill(Color(hex: track))
            .overlay(alignment: .leading) {
                GeometryReader { geometry in
                    Capsule().fill(Color(hex: p.accent))
                        .frame(width: geometry.size.width * min(max(fraction, 0), 1))
                }
            }
            .clipShape(Capsule())
            .frame(width: width, height: height)
    }
}

// MARK: - Rows, fields, banners, hints

/// A selectable list row background: a tint when selected, fill-only hover and pressed.
struct RowBackground: ViewModifier {
    let selected: Bool
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @State private var hover = false
    func body(content: Content) -> some View {
        content
            .background(
                RoundedRectangle(cornerRadius: Radius.md)
                    .fill(
                        selected
                            ? Color(hex: p.selected)
                            : pressed ? Color(hex: p.pressed(.l1)) : hover ? Color(hex: p.hover(.l1)) : .clear)
            )
            .contentShape(RoundedRectangle(cornerRadius: Radius.md))
            .onHover { hover = $0 }
    }
}

/// `ui::list_row`: a clickable row, tint when selected, fill-only hover and pressed.
struct ListRow<Content: View>: View {
    let id: String?
    let selected: Bool
    let action: () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        Pressable(id: id, action: action) { content.modifier(RowBackground(selected: selected)) }
    }
}

/// `ui::field_box`: an inset field box with the two-layer focus ring (a 2 px gap in the
/// parent surface under a 2 px accent ring) when focused.
struct FieldBox<Content: View>: View {
    var parent: Level = .l1
    var focused = false
    /// GPUI's `px_2`/`py_1`/`text_sm` box: 8 px horizontal and 4 px vertical padding, no minimum height, 14/20 regular.
    var compact = false
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p

    var body: some View {
        content
            .ty(compact ? Ty.body.with(size: 14, line: 20) : Ty.body.with(weight: 500))
            .foregroundStyle(Color(hex: p.text))
            .padding(.horizontal, compact ? 8 : 12)
            .padding(.vertical, compact ? 4 : 8)
            .frame(minHeight: compact ? nil : 40)
            .background {
                let sm = Radius.sm
                ZStack {
                    if focused {
                        RoundedRectangle(cornerRadius: sm + 4).fill(Color(hex: p.accent)).padding(-4)
                        RoundedRectangle(cornerRadius: sm + 2).fill(Color(hex: p.surface(parent))).padding(-2)
                    }
                    RoundedRectangle(cornerRadius: sm).fill(Color(hex: p.inset1))
                }
            }
    }
}

/// A banner button: its label comes from Rust.
struct BannerButton {
    let label: String
    let perform: () -> Void
}

/// A banner: a flat ruled strip, no fill, no shadow. The ink carries the tone: text for a
/// warning or a confirmation, danger for an error. Never amber, which belongs to the lamp.
/// A banner's fill, border and text colour by tone, so each one reads at a glance: info
/// takes the lamp's amber, notice the success green, error the danger red.
struct BannerColours: Equatable {
    let fill, border, ink: UInt32

    init(tone: Tone, palette p: Palette) {
        switch tone {
        case .info: (fill, border, ink) = (p.focusTint, p.lamp, p.text)
        case .notice: (fill, border, ink) = (p.successTint, p.success, p.text)
        case .error: (fill, border, ink) = (Self.mix(p.danger, over: p.ground, p.isDark ? 0.16 : 0.10), p.danger, p.danger)
        }
    }

    /// `top` laid over `base` at `alpha`, as an opaque colour.
    static func mix(_ top: UInt32, over base: UInt32, _ alpha: Double) -> UInt32 {
        func channel(_ shift: UInt32) -> UInt32 {
            let t = Double((top >> shift) & 0xFF), b = Double((base >> shift) & 0xFF)
            return UInt32((t * alpha + b * (1 - alpha)).rounded()) << shift
        }
        return channel(16) | channel(8) | channel(0)
    }
}

struct Banner: View {
    let tone: Tone
    let text: String
    /// Settings' own banners are `px_3`/`py_2`/`text_sm` (12/8, 14 regular), not `ui::banner`.
    var settings = false
    /// A text button at the trailing edge, such as Undo.
    var action: BannerButton?
    /// The drawn close button; nil for banners that cannot be dismissed.
    var dismiss: BannerButton?
    @Environment(\.palette) private var p
    var body: some View {
        let colours = BannerColours(tone: tone, palette: p)
        let ink = colours.ink
        HStack(spacing: 12) {
            Text(text).ty(settings ? Ty.body.with(size: 14, line: 22, weight: 400) : Ty.meta.with(weight: 600))
                .foregroundStyle(Color(hex: ink))
                .frame(maxWidth: .infinity, alignment: .leading)
            if let action {
                TextButton(label: action.label, tone: .text, id: "banner-action", ink: ink, action: action.perform)
            }
            if let dismiss {
                IconButton(symbol: "xmark", label: dismiss.label, tone: .text, id: "banner-dismiss", action: dismiss.perform)
            }
        }
        .padding(.leading, settings ? 12 : 14)
        .padding(.trailing, (action ?? dismiss) == nil ? (settings ? 12 : 14) : 8)
        .padding(.vertical, settings ? 8 : (action ?? dismiss) == nil ? 10 : 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: colours.fill)))
        .overlay(RoundedRectangle(cornerRadius: Radius.sm).strokeBorder(Color(hex: colours.border).opacity(0.6), lineWidth: 1))
    }
}

/// A few muted key hints and, when given, the link to every shortcut. Keys are bold and
/// off-white, their actions regular and muted. `pinned` is the board's footer: a rule above,
/// hints from the leading edge and the shortcuts link trailing; otherwise the line is
/// centred inside its screen's content.
/// The one spacing and type style every key-hint legend uses.
enum HintStyle {
    static let spacing: CGFloat = 22
    static let lineSpacing: CGFloat = 4
    @MainActor static var text: TypeStyle { Ty.meta.with(size: 13, line: 18, weight: 400) }
}

struct HintLine: View {
    let keys: [HintState]
    /// The trailing "all shortcuts" link: its label from Rust and what it does.
    var more: BannerButton?
    var pinned = false
    /// The leading and trailing inset of a pinned footer.
    var inset: CGFloat = 48
    @Environment(\.palette) private var p

    private var hints: some View {
        Wrap(spacing: HintStyle.spacing, lineSpacing: HintStyle.lineSpacing, centered: !pinned) {
            ForEach(Array(keys.enumerated()), id: \.offset) { _, hint in
                HintText(hint: hint, style: HintStyle.text, keyColour: Color(hex: p.text))
            }
            if let more, !pinned {
                TextButton(label: more.label, tone: .accent, id: "all-shortcuts", action: more.perform)
            }
        }
        .foregroundStyle(Color(hex: p.muted))
    }

    var body: some View {
        if pinned {
            HStack(alignment: .center, spacing: 16) {
                hints.frame(maxWidth: .infinity, alignment: .leading)
                if let more {
                    TextButton(label: more.label, tone: .muted, id: "all-shortcuts", action: more.perform)
                }
            }
            .padding(.horizontal, inset - 10)
            .padding(.leading, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 44)
            .overlay(alignment: .top) { Rectangle().fill(Color(hex: p.hairline)).frame(height: 1) }
        } else {
            hints
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .center)
        }
    }
}

/// One key hint: the key bold, a space, then the action at the regular weight, in the line's
/// colour. Both runs use exact Instrument Sans faces so the bold is real, not synthesised.
struct HintText: View {
    let hint: HintState
    let style: TypeStyle
    /// The key's own colour; nil keeps the line's colour.
    var keyColour: Color?

    var body: some View {
        Text(Self.attributed(hint, style: style, keyColour: keyColour))
            .lineHeight(.exact(points: style.line))
            // VoiceOver reads "x, mark done" rather than running the two together.
            .accessibilityLabel([hint.key, hint.action].joined(separator: ", "))
    }

    nonisolated static func attributed(
        _ hint: HintState, style: TypeStyle, keyColour: Color? = nil
    ) -> AttributedString {
        var key = AttributedString(hint.key)
        key.font = .custom(style.with(weight: 700).postScriptName, fixedSize: style.size)
        if let keyColour { key.foregroundColor = keyColour }
        var action = AttributedString(" " + hint.action)
        action.font = .custom(style.with(weight: 400).postScriptName, fixedSize: style.size)
        return key + action
    }
}

/// A wrapping row, like GPUI's `flex_wrap`.
struct Wrap: SwiftUI.Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 4
    var alignment: VerticalAlignment = .center
    /// GPUI's `justify_center`: each line is centred in the bounds.
    var centered = false

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = arrange(width: proposal.width ?? .infinity, subviews)
        let width = rows.map(\.width).max() ?? 0
        let height = rows.map(\.height).reduce(0, +) + lineSpacing * CGFloat(max(rows.count - 1, 0))
        return CGSize(width: proposal.width ?? width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in arrange(width: bounds.width, subviews) {
            var x = bounds.minX + (centered ? max(0, (bounds.width - row.width) / 2) : 0)
            for index in row.items {
                let size = subviews[index].sizeThatFits(.unspecified)
                subviews[index].place(at: CGPoint(x: x, y: y + (row.height - size.height) / 2), proposal: .unspecified)
                x += size.width + spacing
            }
            y += row.height + lineSpacing
        }
    }

    private struct Row {
        var items: [Int] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func arrange(width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows = [Row()]
        for (index, view) in subviews.enumerated() {
            let size = view.sizeThatFits(.unspecified)
            let extra = rows[rows.count - 1].items.isEmpty ? size.width : size.width + spacing
            if rows[rows.count - 1].width + extra > width, !rows[rows.count - 1].items.isEmpty {
                rows.append(Row())
            }
            let add = rows[rows.count - 1].items.isEmpty ? size.width : size.width + spacing
            rows[rows.count - 1].items.append(index)
            rows[rows.count - 1].width += add
            rows[rows.count - 1].height = max(rows[rows.count - 1].height, size.height)
        }
        return rows
    }
}

extension String {
    /// GPUI wraps at spaces only: a hyphen is not a break opportunity. A word joiner after
    /// each hyphen keeps "Local-first" together; it has no width and needs no glyph.
    var noHyphenBreak: String { replacingOccurrences(of: "-", with: "-\u{2060}") }
}
