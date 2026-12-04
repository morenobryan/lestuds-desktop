// The Harbor kit in SwiftUI: surfaces, buttons, segments, chips, rows, bars.
// Mirrors crates/lestuds-desktop/src/ui.rs one function at a time.
import AppKit
import SwiftUI

/// How layered shadows are drawn; switch with `e` to compare.
enum ShadowMode: String, CaseIterable {
    /// SwiftUI `.shadow`, spread ignored (the naive port).
    case native = "SwiftUI .shadow (no spread)"
    /// SwiftUI `.shadow` cast by a hidden shape inset by the spread.
    case spread = "SwiftUI .shadow + inset caster (spread)"
    /// CALayer `shadowPath`, spread applied to the path.
    case layer = "CALayer shadowPath (spread)"

    var next: ShadowMode {
        let all = Self.allCases
        return all[(all.firstIndex(of: self)! + 1) % all.count]
    }
}

private struct ShadowModeKey: EnvironmentKey {
    static let defaultValue = ShadowMode.spread
}

extension EnvironmentValues {
    var shadowMode: ShadowMode {
        get { self[ShadowModeKey.self] }
        set { self[ShadowModeKey.self] = newValue }
    }
}

// MARK: - Layered shadows

/// CSS blur radius is twice the Gaussian sigma; SwiftUI and CALayer take roughly sigma*2/2.
private func radius(_ blur: CGFloat) -> CGFloat { blur / 2 }

/// The shadows of an elevation, drawn behind a rounded rect of `corner` radius.
struct ShadowStack: View {
    let elevation: Elevation
    let corner: CGFloat
    @Environment(\.palette) private var p
    @Environment(\.shadowMode) private var mode

    var body: some View {
        let layers = p.layers(elevation)
        let colour = Color(hex: p.shadow)
        switch mode {
        case .native:
            ZStack {
                ForEach(Array(layers.enumerated()), id: \.offset) { _, l in
                    RoundedRectangle(cornerRadius: corner)
                        .fill(Color(hex: p.ground))
                        .shadow(color: colour.opacity(l.alpha), radius: radius(l.blur), x: 0, y: l.y)
                }
            }
        case .spread:
            ZStack {
                ForEach(Array(layers.enumerated()), id: \.offset) { _, l in
                    // A caster shrunk (or grown) by the spread; with negative spread it hides
                    // entirely behind the opaque surface, so only its shadow shows.
                    RoundedRectangle(cornerRadius: max(corner + l.spread, 0))
                        .fill(Color(hex: p.surface(.l1)))
                        .padding(-l.spread)
                        .shadow(color: colour.opacity(l.alpha), radius: radius(l.blur), x: 0, y: l.y)
                }
            }
        case .layer:
            LayerShadows(layers: layers, corner: corner, colour: NSColor(colour))
        }
    }
}

/// CALayer shadows: one sublayer per token layer, spread applied to the shadow path.
private struct LayerShadows: NSViewRepresentable {
    let layers: [ShadowLayer]
    let corner: CGFloat
    let colour: NSColor

    final class ShadowView: NSView {
        var spec: ([ShadowLayer], CGFloat, NSColor) = ([], 0, .black) { didSet { needsLayout = true } }
        override init(frame: NSRect) {
            super.init(frame: frame)
            wantsLayer = true
            layer?.masksToBounds = false
        }
        required init?(coder: NSCoder) { fatalError() }

        override func layout() {
            super.layout()
            guard let root = layer else { return }
            root.sublayers?.forEach { $0.removeFromSuperlayer() }
            let (layers, corner, colour) = spec
            for l in layers {
                let s = CALayer()
                s.frame = bounds
                let rect = bounds.insetBy(dx: -l.spread, dy: -l.spread)
                let r = max(corner + l.spread, 0)
                s.shadowPath = CGPath(roundedRect: rect, cornerWidth: r, cornerHeight: r, transform: nil)
                s.shadowColor = colour.cgColor
                s.shadowOpacity = Float(l.alpha)
                s.shadowRadius = radius(l.blur)
                // AppKit layers are y-up: a downward offset is negative.
                s.shadowOffset = CGSize(width: 0, height: -l.y)
                root.addSublayer(s)
            }
        }
    }

    func makeNSView(context: Context) -> ShadowView { ShadowView() }
    func updateNSView(_ view: ShadowView, context: Context) { view.spec = (layers, corner, colour) }
}

// MARK: - Surfaces

/// A surface at a level: fill, radius, layered shadows and the dark inner highlight.
/// SwiftUI has a real inner shadow, so the highlight follows the spec (`inset 0 1 0`)
/// instead of GPUI's 1 px strip.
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
            if let a = p.highlight(level) {
                shape.fill(fill.shadow(.inner(color: .white.opacity(a), radius: 0, x: 0, y: 1)))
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
        SurfaceBackground(level: p.dark ? .l2 : .l1, elevation: .e2, corner: Radius.xl2)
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
    var action: () -> Void = {}
    @Environment(\.palette) private var p
    @State private var hover = false
    @State private var pressed = false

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
        .frame(height: height)
        .background {
            let shape = Capsule()
            if primary {
                ZStack {
                    if !pressed { ShadowStack(elevation: .ep, corner: height / 2) }
                    shape.fill(Color(hex: pressed ? p.keyOnAccent : p.accent))
                }
            } else {
                shape.fill(Color(hex: pressed ? p.pressed(.l1) : hover ? p.hover(.l1) : p.inset1))
            }
        }
        .contentShape(Capsule())
        .onHover { hover = $0 }
        .gesture(DragGesture(minimumDistance: 0)
            .onChanged { _ in pressed = true }
            .onEnded { _ in pressed = false; action() })
    }
}

struct SegTrack<Content: View>: View {
    var onCard = false
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    var body: some View {
        HStack(spacing: 2) { content }
            .padding(3)
            .background(RoundedRectangle(cornerRadius: 22).fill(Color(hex: onCard ? p.inset1 : p.inset0)))
    }
}

struct Segment: View {
    let label: String
    let active: Bool
    let action: () -> Void
    @Environment(\.palette) private var p
    @State private var hover = false
    var body: some View {
        Text(label).ty(Ty.label)
            .foregroundStyle(Color(hex: active || hover ? p.text : p.muted))
            .padding(.horizontal, 15)
            .frame(minWidth: 50, minHeight: 36, maxHeight: 36)
            .background {
                if active {
                    ZStack {
                        ShadowStack(elevation: .ep, corner: 18)
                        Capsule().fill(Color(hex: p.raised))
                    }
                }
            }
            .contentShape(Capsule())
            .onHover { hover = $0 }
            .onTapGesture(perform: action)
    }
}

struct NavTab: View {
    let label: String
    var count: Int?
    let active: Bool
    @Environment(\.palette) private var p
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
                GeometryReader { g in
                    Capsule().fill(Color(hex: p.accent))
                        .frame(width: g.size.width * min(max(fraction, 0), 1))
                }
            }
            .clipShape(Capsule())
            .frame(width: width, height: height)
    }
}

/// A selectable list row background: a tint when selected, fill-only hover.
struct RowBackground: ViewModifier {
    let selected: Bool
    @Environment(\.palette) private var p
    @State private var hover = false
    func body(content: Content) -> some View {
        content
            .background(RoundedRectangle(cornerRadius: Radius.md)
                .fill(selected ? Color(hex: p.selected) : hover ? Color(hex: p.hover(.l1)) : .clear))
            .contentShape(RoundedRectangle(cornerRadius: Radius.md))
            .onHover { hover = $0 }
    }
}

/// A wrapping row, like GPUI's `flex_wrap`.
struct Wrap: Layout {
    var spacing: CGFloat = 8
    var lineSpacing: CGFloat = 4
    var alignment: VerticalAlignment = .center

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = arrange(width: proposal.width ?? .infinity, subviews)
        let width = rows.map(\.width).max() ?? 0
        let height = rows.map(\.height).reduce(0, +) + lineSpacing * CGFloat(max(rows.count - 1, 0))
        return CGSize(width: proposal.width ?? width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in arrange(width: bounds.width, subviews) {
            var x = bounds.minX
            for i in row.items {
                let size = subviews[i].sizeThatFits(.unspecified)
                subviews[i].place(at: CGPoint(x: x, y: y + (row.height - size.height) / 2), proposal: .unspecified)
                x += size.width + spacing
            }
            y += row.height + lineSpacing
        }
    }

    private struct Row { var items: [Int] = []; var width: CGFloat = 0; var height: CGFloat = 0 }

    private func arrange(width: CGFloat, _ subviews: Subviews) -> [Row] {
        var rows = [Row()]
        for (i, view) in subviews.enumerated() {
            let size = view.sizeThatFits(.unspecified)
            let extra = rows[rows.count - 1].items.isEmpty ? size.width : size.width + spacing
            if rows[rows.count - 1].width + extra > width, !rows[rows.count - 1].items.isEmpty {
                rows.append(Row())
            }
            let add = rows[rows.count - 1].items.isEmpty ? size.width : size.width + spacing
            rows[rows.count - 1].items.append(i)
            rows[rows.count - 1].width += add
            rows[rows.count - 1].height = max(rows[rows.count - 1].height, size.height)
        }
        return rows
    }
}
