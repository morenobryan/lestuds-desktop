// The pieces the departure-board screens share: ruled tables, column heads, quiet and key
// chips, the lane-chip line, and the board's checkbox. The Bench, Inbox and Review all draw
// with these. No strings live here: every label is handed in from Rust's view state.
import AppKit
import SwiftUI

/// How much room a board screen has: the page inset and whether action chips shrink to keys.
enum BoardTier: Equatable {
    case wide, roomy, narrow, tight

    nonisolated static func forWidth(_ width: CGFloat) -> BoardTier {
        if width >= 1240 { return .wide }
        if width >= 980 { return .roomy }
        if width >= 820 { return .narrow }
        return .tight
    }

    var inset: CGFloat {
        switch self {
        case .wide: 48
        case .roomy: 40
        case .narrow: 32
        case .tight: 24
        }
    }

    /// Below the widest tier the action chips shrink to their keys; the words are the tooltip.
    var keyOnlyActions: Bool { self != .wide }
}

/// A lane's line colour: a small rounded square drawn before the lane's name. The name always
/// sits beside it, so colour is never the only cue. The index comes from Rust; a nil index
/// (an unfiled item) draws nothing.
struct LaneSwatch: View {
    let index: Int?
    var size: CGFloat = 10
    @Environment(\.palette) private var p

    var body: some View {
        if let index {
            RoundedRectangle(cornerRadius: 2)
                .fill(Color(hex: p.lane(index)))
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        }
    }
}

extension NSImage {
    /// A lane swatch as an image, for native menu items (which cannot host a SwiftUI shape).
    /// Not a template, so the menu keeps its colour.
    @MainActor
    static func laneSwatch(hex: UInt32, size: CGFloat = 10) -> NSImage {
        let key = SwatchKey(hex: hex, size: size)
        if let cached = swatchCache[key] { return cached }
        let image = NSImage(size: NSSize(width: size, height: size), flipped: false) { rect in
            NSColor(
                srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                blue: CGFloat(hex & 0xFF) / 255, alpha: 1
            ).setFill()
            NSBezierPath(roundedRect: rect, xRadius: 2, yRadius: 2).fill()
            return true
        }
        image.isTemplate = false
        swatchCache[key] = image
        return image
    }

    private struct SwatchKey: Hashable {
        let hex: UInt32
        let size: CGFloat
    }

    @MainActor private static var swatchCache: [SwatchKey: NSImage] = [:]
}

/// One hairline across the board.
struct BoardRule: View {
    @Environment(\.palette) private var p
    var body: some View { Rectangle().fill(Color(hex: p.hairlineGround)).frame(height: 1) }
}

/// A column head in condensed caps. A nil width fills the remaining row.
struct BoardHead: View {
    let label: String
    var width: CGFloat?
    var trailing = false
    @Environment(\.palette) private var p

    var body: some View {
        Text(label).textCase(.uppercase).ty(Ty.column)
            .foregroundStyle(Color(hex: p.muted))
            .lineLimit(1)
            .padding(.horizontal, 16)
            .frame(width: width, alignment: trailing ? .trailing : .leading)
            .frame(maxWidth: width == nil ? .infinity : nil, alignment: trailing ? .trailing : .leading)
    }
}

/// A row's fill on a ruled board: the selected tint, a wash on hover, else the ground.
struct BoardSelectionBackground: ViewModifier {
    let selected: Bool
    let hover: Bool
    @Environment(\.palette) private var p

    func body(content: Content) -> some View {
        let fill: Color = selected ? Color(hex: p.selected) : hover ? Color(hex: p.hover(.l0)) : .clear
        content.background(fill)
    }
}

/// The board's checkbox: a 18 pt square with a 1.5 pt outline in muted ink; checked it is a
/// text-colour square with a ground-colour check. Never the accent.
struct BoardCheckbox: View {
    let checked: Bool
    @Environment(\.palette) private var p

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.xs)
        ZStack {
            if checked {
                shape.fill(Color(hex: p.text))
                Image(systemName: "checkmark")
                    .font(.system(size: 11, weight: .bold))
                    .foregroundStyle(Color(hex: p.ground))
            } else {
                shape.strokeBorder(Color(hex: p.muted), lineWidth: 1.5)
            }
        }
        .frame(width: 18, height: 18)
        .frame(width: 28, height: 28)
        .contentShape(Rectangle())
    }
}

// MARK: - Chips

/// The shell of every chip: 28 pt tall, a 1 pt outline, the inset fill.
struct ChipFace<Content: View>: View {
    var minWidth: CGFloat?
    var height: CGFloat = 28
    var ink: UInt32?
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @Environment(\.isFocused) private var focused
    @State private var hover = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.sm)
        content
            .foregroundStyle(Color(hex: ink ?? p.text))
            .padding(.horizontal, 10)
            .frame(minWidth: minWidth)
            .frame(height: height)
            .background(shape.fill(Color(hex: pressed ? p.pressed(.l0) : hover ? p.hover(.l1) : p.inset1)))
            .overlay(shape.strokeBorder(Color(hex: p.outline), lineWidth: 1))
            .overlay { if focused { shape.strokeBorder(Color(hex: p.accent), lineWidth: 2) } }
            .contentShape(shape)
            .onHover { hover = $0 }
            .fixedSize()
    }
}

/// A quiet action chip: the key bold, the action regular.
struct ActionChip: View {
    let hint: HintState
    /// The action's full name for VoiceOver.
    let label: String
    /// Draw the key alone; the action's words become the tooltip.
    let keyOnly: Bool
    var ink: UInt32?
    let id: String
    let action: () -> Void

    var body: some View {
        Pressable(id: id, action: action) { ActionChipFace(hint: hint, keyOnly: keyOnly, ink: ink) }
            .focusEffectDisabled()
            .accessibilityLabel(label)
            .help(keyOnly ? hint.action : "")
    }
}

struct ActionChipFace: View {
    let hint: HintState
    let keyOnly: Bool
    var ink: UInt32?
    @Environment(\.palette) private var p

    var body: some View {
        ChipFace(minWidth: keyOnly ? 32 : nil, ink: ink) {
            if keyOnly {
                Text(hint.key).ty(Ty.meta.with(size: 12.5, line: 16, weight: 700))
            } else {
                HintText(
                    hint: hint, style: Ty.meta.with(size: 12.5, line: 16, weight: 400),
                    keyColour: Color(hex: ink ?? p.text))
            }
        }
    }
}

/// A chip with words only, for actions that have no key.
struct QuietChip: View {
    let label: String
    var ink: UInt32?
    /// A 24 pt chip for a row's sub-line.
    var compact = false
    var id: String?
    let action: () -> Void

    var body: some View {
        Pressable(id: id, action: action) { QuietChipFace(label: label, ink: ink, compact: compact) }
            .focusEffectDisabled()
    }
}

struct QuietChipFace: View {
    let label: String
    var ink: UInt32?
    var compact = false

    var body: some View {
        ChipFace(height: compact ? 24 : 28, ink: ink) {
            Text(label).ty(Ty.meta.with(size: compact ? 12 : 12.5, line: 16, weight: 500))
        }
    }
}

/// The one filled chip a row may carry: text colour on the ground colour.
struct FilledChip: View {
    let hint: HintState
    let label: String
    let keyOnly: Bool
    let id: String
    let action: () -> Void

    var body: some View {
        Pressable(id: id, action: action) { FilledChipFace(hint: hint, keyOnly: keyOnly) }
            .focusEffectDisabled()
            .accessibilityLabel(label)
            .help(keyOnly ? hint.action : "")
    }
}

private struct FilledChipFace: View {
    let hint: HintState
    let keyOnly: Bool
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @Environment(\.isFocused) private var focused
    @State private var hover = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.sm)
        Group {
            if keyOnly {
                Text(hint.key).ty(Ty.meta.with(size: 12.5, line: 16, weight: 700))
            } else {
                HintText(
                    hint: hint, style: Ty.meta.with(size: 12.5, line: 16, weight: 400),
                    keyColour: Color(hex: p.ground))
            }
        }
        .foregroundStyle(Color(hex: p.ground))
        .padding(.horizontal, keyOnly ? 10 : 9)
        .frame(minWidth: keyOnly ? 32 : nil)
        .frame(height: 28)
        .background(shape.fill(Color(hex: p.text).opacity(pressed ? 0.78 : hover ? 0.9 : 1)))
        .overlay { if focused { shape.strokeBorder(Color(hex: p.accent), lineWidth: 2) } }
        .contentShape(shape)
        .onHover { hover = $0 }
        .fixedSize()
    }
}

/// The one filled chip a dialog may carry for its primary action: words only, text colour on
/// the ground colour. For actions that have no key.
struct PrimaryChip: View {
    let label: String
    var id: String?
    let action: () -> Void
    @Environment(\.palette) private var p

    var body: some View {
        Pressable(id: id, action: action) { PrimaryChipFace(label: label) }
            .focusEffectDisabled()
    }
}

private struct PrimaryChipFace: View {
    let label: String
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @Environment(\.isFocused) private var focused
    @State private var hover = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.sm)
        Text(label).ty(Ty.meta.with(size: 12.5, line: 16, weight: 600))
            .foregroundStyle(Color(hex: p.ground))
            .padding(.horizontal, 12)
            .frame(height: 28)
            .background(shape.fill(Color(hex: p.text).opacity(pressed ? 0.78 : hover ? 0.9 : 1)))
            .overlay { if focused { shape.strokeBorder(Color(hex: p.accent), lineWidth: 2) } }
            .contentShape(shape)
            .onHover { hover = $0 }
            .fixedSize()
    }
}

/// A lane filter chip: the chosen one is outlined, the focus lane carries the tint.
struct LaneChipFace<Content: View>: View {
    let focus: Bool
    let chosen: Bool
    /// A lane with nothing for this moment: muted ink, still clickable.
    var dimmed = false
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.sm)
        content
            .ty(Ty.label.with(size: 13, line: 18, weight: chosen ? 600 : 500))
            .foregroundStyle(Color(hex: (focus || chosen) && !dimmed ? p.text : p.muted))
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background {
                if focus {
                    shape.fill(Color(hex: p.focusTint))
                } else if chosen {
                    shape.fill(Color(hex: p.inset1))
                } else if hover {
                    shape.fill(Color(hex: p.hover(.l0)))
                }
            }
            .overlay { if chosen { shape.strokeBorder(Color(hex: p.outline), lineWidth: 1) } }
            .contentShape(Rectangle())
            .onHover { hover = $0 }
    }
}

/// A note on a board screen: a flat ruled box, no fill, no shadow. The ink carries the tone.
struct BoardNote<Content: View>: View {
    var ink: UInt32?
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p

    var body: some View {
        content
            .foregroundStyle(Color(hex: ink ?? p.text))
            .padding(.horizontal, 14).padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(RoundedRectangle(cornerRadius: Radius.sm).strokeBorder(Color(hex: p.outline), lineWidth: 1))
    }
}

/// A floating picker on a board screen: the overlay fill, a 1 pt outline, the e3 shadow. A
/// picker takes the small radius; the palette and the sheets take the large one.
struct BoardPopover<Content: View>: View {
    var corner: CGFloat = Radius.sm
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p

    var body: some View {
        content.background {
            ZStack {
                ShadowStack(elevation: .e3, corner: corner)
                RoundedRectangle(cornerRadius: corner).fill(Color(hex: p.overlay))
                RoundedRectangle(cornerRadius: corner).strokeBorder(Color(hex: p.outline), lineWidth: 1)
            }
        }
    }
}

// MARK: - Ruled sections

/// A ruled section head: a hairline, then the title in condensed caps. No horizontal inset,
/// so it sits flush with the column it heads.
struct BoardSectionHead: View {
    let label: String
    var trailing: String?
    /// Boards use small caps column heads; Settings uses a sentence-case serif title so its
    /// heads stand clear of the rows beneath them.
    var titled = false
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardRule()
            HStack(spacing: 12) {
                Group {
                    if titled {
                        Text(label).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                    } else {
                        Text(label).textCase(.uppercase).ty(Ty.column)
                            .foregroundStyle(Color(hex: p.muted))
                    }
                }
                    .lineLimit(1)
                Spacer(minLength: 0)
                if let trailing {
                    Text(trailing).ty(Ty.meta.with(weight: 400)).monospacedDigit()
                        .foregroundStyle(Color(hex: p.muted))
                }
            }
            .padding(.top, titled ? 20 : 12).padding(.bottom, titled ? 8 : 10)
        }
        .accessibilityAddTraits(.isHeader)
    }
}

/// A thin progress line: a hairline track with a quiet-ink fill. Never the accent, never loud.
struct BoardProgress: View {
    let fraction: Double
    var height: CGFloat = 2
    @Environment(\.palette) private var p

    var body: some View {
        Rectangle().fill(Color(hex: p.hairlineGround))
            .overlay(alignment: .leading) {
                GeometryReader { geometry in
                    Rectangle().fill(Color(hex: p.muted))
                        .frame(width: geometry.size.width * min(max(fraction, 0), 1))
                }
            }
            .frame(height: height)
    }
}

/// A control with its key caption above: the keys bold and off-white, the caption muted.
struct BoardControl<Segments: View>: View {
    let hint: HintState
    var size = SegSize.regular
    @ViewBuilder let segments: Segments
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HintText(
                hint: hint, style: Ty.meta.with(size: 11, line: 14, weight: 400),
                keyColour: Color(hex: p.text))
                .foregroundStyle(Color(hex: p.muted))
                .padding(.leading, 2)
            SegTrack(size: size) { segments }
        }
    }
}

/// One row of a ruled definition table: a caps label in a fixed column, the value beside it.
struct BoardDefinition<Value: View>: View {
    let label: String
    var labelWidth: CGFloat = 112
    var alignment: VerticalAlignment = .firstTextBaseline
    @ViewBuilder let value: Value
    @Environment(\.palette) private var p

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: alignment, spacing: 16) {
                Text(label).textCase(.uppercase).ty(Ty.column)
                    .foregroundStyle(Color(hex: p.muted))
                    .lineLimit(1)
                    .frame(width: labelWidth, alignment: .leading)
                value.frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.vertical, 12)
            BoardRule()
        }
    }
}
