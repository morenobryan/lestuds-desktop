// The Harbor kit in SwiftUI: surfaces, buttons, segments, chips, rows, bars, fields,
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

struct KeyChip: View {
    let label: String
    let kind: ChipKind
    @Environment(\.palette) private var p
    var body: some View {
        let (fill, text): (UInt32, UInt32) = switch kind {
        case .ground: (p.inset0, p.muted)
        case .card: (p.inset1, p.muted)
        case .filled: (p.card, p.muted)
        case .onAccent: (p.keyOnAccent, p.keyOnAccentText)
        }
        Text(label).ty(Ty.key)
            .foregroundStyle(Color(hex: text))
            .padding(.horizontal, 6)
            .background(RoundedRectangle(cornerRadius: Radius.xs).fill(Color(hex: fill)))
    }
}

struct Caps: View {
    let label: String
    let colour: Color
    var body: some View { Text(label).ty(Ty.caps).foregroundStyle(colour) }
}

enum ButtonKind { case primary, secondary }

struct PillButton: View {
    let label: String
    var kind = ButtonKind.secondary
    var small = true
    var key: String?
    var id: String?
    /// Stretch across the container (GPUI buttons that are a direct child of a column).
    var fill = false
    var action: () -> Void = {}

    var body: some View {
        Pressable(id: id, action: action) {
            PillFace(label: label, kind: kind, small: small, key: key, fill: fill)
        }
    }
}

private struct PillFace: View {
    let label: String
    let kind: ButtonKind
    let small: Bool
    let key: String?
    var fill = false
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @State private var hover = false

    var body: some View {
        let height: CGFloat = small ? 36 : 46
        let style = small ? Ty.label : Ty.label.with(size: 15, line: 22)
        let primary = kind == .primary
        HStack(spacing: 10) {
            Text(label).ty(primary ? style.with(weight: 700) : style)
            if let key { KeyChip(label: key, kind: primary ? .onAccent : .filled) }
        }
        .foregroundStyle(Color(hex: primary ? p.onAccent : p.text))
        .padding(.horizontal, small ? 16 : 22)
        .frame(maxWidth: fill ? .infinity : nil)
        .frame(height: height)
        .background {
            if primary {
                ZStack {
                    if !pressed { ShadowStack(elevation: .ep, corner: height / 2) }
                    Capsule().fill(Color(hex: pressed ? p.keyOnAccent : p.accent))
                }
            } else {
                Capsule().fill(Color(hex: pressed ? p.pressed(.l1) : hover ? p.hover(.l1) : p.inset1))
            }
        }
        .contentShape(Capsule())
        .onHover { hover = $0 }
    }
}

/// Segment sizing: GPUI's `small` flag on `seg_track`/`segment`.
struct SegSize: Sendable {
    let trackRadius, height, minWidth, horizontalPadding, labelSize, labelLine: CGFloat
    static let regular = SegSize(
        trackRadius: 22, height: 36, minWidth: 50, horizontalPadding: 15, labelSize: 14, labelLine: 20)
    static let small = SegSize(
        trackRadius: 18, height: 30, minWidth: 40, horizontalPadding: 12, labelSize: 13, labelLine: 18)
}

struct SegTrack<Content: View>: View {
    var onCard = false
    var size = SegSize.regular
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    var body: some View {
        HStack(spacing: 2) { content }
            .padding(3)
            .background(RoundedRectangle(cornerRadius: size.trackRadius).fill(Color(hex: onCard ? p.inset1 : p.inset0)))
    }
}

struct Segment: View {
    let label: String
    let active: Bool
    var size = SegSize.regular
    var id: String?
    let action: () -> Void

    var body: some View {
        Pressable(id: id, action: action) { SegmentFace(label: label, active: active, size: size) }
    }
}

private struct SegmentFace: View {
    let label: String
    let active: Bool
    let size: SegSize
    @Environment(\.palette) private var p
    @State private var hover = false
    var body: some View {
        Text(label).ty(Ty.label.with(size: size.labelSize, line: size.labelLine))
            .foregroundStyle(Color(hex: active || hover ? p.text : p.muted))
            .padding(.horizontal, size.horizontalPadding)
            .frame(minWidth: size.minWidth, minHeight: size.height, maxHeight: size.height)
            .background {
                if active {
                    ZStack {
                        ShadowStack(elevation: .ep, corner: size.height / 2)
                        Capsule().fill(Color(hex: p.raised))
                    }
                }
            }
            .contentShape(Capsule())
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
    }
}

private struct NavTabFace: View {
    let label: String
    let count: Int?
    let active: Bool
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @State private var hover = false
    var body: some View {
        HStack(spacing: 6) {
            Text(label).ty(Ty.label)
            if let count {
                Text("\(count)").ty(Ty.key)
                    .foregroundStyle(Color(hex: p.muted))
                    .padding(.horizontal, 6)
                    .background(RoundedRectangle(cornerRadius: 9).fill(Color(hex: active ? p.inset1 : p.inset0)))
            }
        }
        .foregroundStyle(Color(hex: active ? p.text : p.muted))
        .padding(.horizontal, 12)
        .frame(height: 30)
        .background {
            let shape = RoundedRectangle(cornerRadius: Radius.sm)
            if active {
                ZStack {
                    ShadowStack(elevation: .ep, corner: Radius.sm)
                    shape.fill(Color(hex: p.raised))
                }
            } else if pressed {
                shape.fill(Color(hex: p.pressed(.l0)))
            } else if hover {
                shape.fill(Color(hex: p.hover(.l0)))
            }
        }
        .contentShape(Rectangle())
        .onHover { hover = $0 }
    }
}

struct StatusChip: View {
    let label: String
    let reading: Bool
    let onSelected: Bool
    @Environment(\.palette) private var p
    var body: some View {
        let fill = onSelected ? p.card : reading ? p.selected : p.inset1
        Text(label).ty(Ty.label.with(size: 12, line: 20))
            .foregroundStyle(Color(hex: reading ? p.accent : p.muted))
            .padding(.horizontal, 9)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color(hex: fill)))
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

/// `ui::banner`: a tinted rounded line, no border.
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
        let (fill, ink): (UInt32, UInt32) = switch tone {
        case .info: (p.focusTint, p.starText)
        case .error: (p.inset1, p.danger)
        }
        HStack(spacing: 12) {
            Text(text).ty(settings ? Ty.body.with(size: 14, line: 22, weight: 400) : Ty.meta)
                .foregroundStyle(Color(hex: ink))
                .frame(maxWidth: .infinity, alignment: .leading)
            if let action {
                Pressable(id: "banner-action", action: action.perform) {
                    Text(action.label).ty(Ty.label)
                        .foregroundStyle(Color(hex: ink))
                        .padding(.horizontal, 10)
                        .frame(height: 28)
                        .background(Capsule().fill(Color(hex: p.inset0)))
                }
            }
            if let dismiss {
                Pressable(id: "banner-dismiss", action: dismiss.perform) {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Color(hex: ink))
                        .frame(width: 28, height: 28)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(dismiss.label)
            }
        }
        .padding(.leading, settings ? 12 : 14)
        .padding(.trailing, (action ?? dismiss) == nil ? (settings ? 12 : 14) : 8)
        .padding(.vertical, settings ? 8 : (action ?? dismiss) == nil ? 10 : 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: fill)))
    }
}

/// `ui::hint_line`: the muted key hints under a screen.
struct HintLine: View {
    let keys: [String]
    @Environment(\.palette) private var p
    var body: some View {
        Wrap(spacing: 22, lineSpacing: 4, centered: true) {
            ForEach(Array(keys.enumerated()), id: \.offset) { _, key in Text(key) }
        }
        .ty(Ty.meta.with(size: 12, line: 18, weight: 400))
        .foregroundStyle(Color(hex: p.muted))
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .center)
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
