// The departure-board pieces the screens share: the lane bar, status pill, chips, the board row,
// caps captions, the undo toast. Every word is handed in from the core; nothing here words text.
import LestudsCommon
import SafariServices
import SwiftUI

/// A lane's colour as a small rounded dot beside its name. A nil slot (an unfiled item) draws nothing.
struct LaneDot: View {
    let slot: Int?
    var size: CGFloat = 10
    @Environment(\.palette) private var p

    var body: some View {
        if let slot {
            Circle().fill(Color(hex: p.lane(slot)))
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        }
    }
}

/// Now (the lamp), Fits (the signal green, outlined) or Later (outlined, muted).
struct StatusPill: View {
    let status: BoardStatus
    let label: String
    @Environment(\.palette) private var p

    var body: some View {
        let shape = Capsule()
        Text(label.uppercased())
            .ty(Ty.caps.with(size: 11), relativeTo: .caption2)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .foregroundStyle(Color(hex: ink))
            .background { if status == .now { shape.fill(Color(hex: p.lamp)) } }
            .overlay { if status != .now { shape.strokeBorder(Color(hex: ink).opacity(0.7), lineWidth: 1) } }
            .fixedSize()
    }

    private var ink: UInt32 {
        switch status {
        case .now: p.onLamp
        case .fits: p.success
        case .later: p.muted
        }
    }
}

/// A caps column label such as `LONGER THAN 15 MIN`.
struct CapsLabel: View {
    let text: String
    @Environment(\.palette) private var p

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text.uppercased())
            .ty(Ty.column, relativeTo: .caption)
            .foregroundStyle(Color(hex: p.muted))
            .accessibilityAddTraits(.isHeader)
    }
}

/// One row of a board: lane bar, kind icon, serif title, a meta line, length and status.
struct BoardRow: View {
    let laneSlot: Int?
    let medium: Medium
    let title: String
    var meta: String?
    let length: String
    var status: (BoardStatus, String)?
    var progress: Double = 0
    var progressLabel: String?
    var boarding = false
    var accessory: AnyView?

    @Environment(\.palette) private var p
    @Environment(\.dynamicTypeSize) private var type

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            KindIcon(medium, size: 22)
                .foregroundStyle(Color(hex: p.muted))
                .padding(.top, 3)
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .ty(Ty.title, relativeTo: .title3)
                    .foregroundStyle(Color(hex: p.text))
                    .lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)
                if let meta, !meta.isEmpty {
                    Text(meta)
                        .ty(Ty.meta, relativeTo: .footnote)
                        .foregroundStyle(Color(hex: p.muted))
                        .lineLimit(2)
                }
                if progress > 0 {
                    ProgressBar(value: progress)
                        .frame(height: 3)
                        .padding(.top, 4)
                        .accessibilityHidden(true)
                }
                if type.isAccessibilitySize { trailingColumn }
            }
            if !type.isAccessibilitySize {
                Spacer(minLength: 4)
                trailingColumn
            }
        }
        .padding(.vertical, 12)
        .padding(.leading, 20)
        .padding(.trailing, 16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .leading) {
            Rectangle().fill(p.laneColorOrClear(laneSlot)).frame(width: 4)
        }
        .accessibilityElement(children: .combine)
    }

    private var trailingColumn: some View {
        VStack(alignment: type.isAccessibilitySize ? .leading : .trailing, spacing: 6) {
            Text(length)
                .ty(Ty.label, relativeTo: .subheadline)
                .monospacedDigit()
                .foregroundStyle(Color(hex: p.text))
            if let status { StatusPill(status: status.0, label: status.1) }
            if let progressLabel {
                Text(progressLabel)
                    .ty(Ty.meta, relativeTo: .footnote)
                    .monospacedDigit()
                    .foregroundStyle(Color(hex: p.muted))
            }
            if let accessory { accessory }
        }
    }
}

struct ProgressBar: View {
    let value: Double
    @Environment(\.palette) private var p

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .leading) {
                Capsule().fill(Color(hex: p.hairline))
                Capsule().fill(Color(hex: p.text)).frame(width: proxy.size.width * min(1, max(0, value)))
            }
        }
    }
}

/// The ground colour behind a screen, for lists and scrolls.
extension View {
    func lestudsGround() -> some View { modifier(GroundModifier()) }
}

private struct GroundModifier: ViewModifier {
    @Environment(\.palette) private var p
    func body(content: Content) -> some View {
        content
            .scrollContentBackground(.hidden)
            .background(Color(hex: p.ground))
    }
}

// MARK: Chips

/// A selectable chip: ink fill when chosen, the inset fill with an outline otherwise.
struct ChipLabel: View {
    let title: String
    var chosen = false
    var laneSlot: Int?
    var fills = false
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 6) {
            if let laneSlot { LaneDot(slot: laneSlot, size: 9) }
            Text(title)
                .ty(Ty.meta.with(size: 15, weight: 600), relativeTo: .subheadline)
                .lineLimit(1)
        }
        .foregroundStyle(Color(hex: chosen ? p.onAccent : p.text))
        .padding(.horizontal, 14)
        .frame(maxWidth: fills ? .infinity : nil, minHeight: 44)
        .background(Capsule().fill(Color(hex: chosen ? p.accent : p.inset1)))
        .overlay(Capsule().strokeBorder(Color(hex: chosen ? p.accent : p.outline), lineWidth: 1))
        .contentShape(Capsule())
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}

// MARK: Toast

struct ToastView: View {
    let toast: Toast
    let undo: () -> Void
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 14) {
            Text(toast.label)
                .ty(Ty.label.with(size: 15), relativeTo: .subheadline)
                .foregroundStyle(Color(hex: p.onAccent))
                .lineLimit(2)
            if toast.undoToken != nil {
                Button(action: undo) {
                    Text("Undo")
                        .ty(Ty.label.with(size: 15, weight: 700), relativeTo: .subheadline)
                        .foregroundStyle(Color(hex: p.isDark ? Palette.light.starText : Palette.dark.lamp))
                        .frame(minHeight: 44)
                }
                .accessibilityHint("Reverses the last change")
            }
        }
        .padding(.leading, 18)
        .padding(.trailing, toast.undoToken == nil ? 18 : 14)
        .padding(.vertical, 2)
        .background(Capsule().fill(Color(hex: p.accent)))
        .shadow(color: .black.opacity(0.22), radius: 14, y: 6)
        .padding(.horizontal, 16)
        .transition(.move(edge: .bottom).combined(with: .opacity))
        // One element with Undo as an action, so VoiceOver users reach it from the actions
        // rotor on the toast instead of having to find the small button.
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(toast.label)
        .modifier(UndoAction(enabled: toast.undoToken != nil, undo: undo))
    }
}

private struct UndoAction: ViewModifier {
    let enabled: Bool
    let undo: () -> Void

    func body(content: Content) -> some View {
        if enabled { content.accessibilityAction(named: "Undo", undo) } else { content }
    }
}

/// A failed command's message, inside the sheet it came from. Tap to dismiss.
struct SheetErrorBanner: View {
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p

    var body: some View {
        if let message = model.errorMessage {
            Button { model.errorMessage = nil } label: {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Image(systemName: "exclamationmark.circle.fill")
                    Text(message)
                        .ty(Ty.label.with(size: 15), relativeTo: .subheadline)
                        .multilineTextAlignment(.leading)
                    Spacer(minLength: 0)
                }
                .foregroundStyle(Color(hex: p.danger))
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity)
                .background(Color(hex: p.danger).opacity(0.12))
            }
            .buttonStyle(.plain)
            .accessibilityHint("Dismiss")
            .onAppear { AccessibilityNotification.Announcement("That didn't work. \(message)").post() }
            .transition(.move(edge: .bottom).combined(with: .opacity))
        }
    }
}

// MARK: Safari

struct SafariView: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> SFSafariViewController {
        let configuration = SFSafariViewController.Configuration()
        configuration.entersReaderIfAvailable = false
        return SFSafariViewController(url: url, configuration: configuration)
    }

    func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}

extension URL: @retroactive Identifiable {
    public var id: String { absoluteString }
}

/// A screen's title in the serif, as the first row of a list (the nav bar keeps only its buttons).
struct SerifTitle: View {
    let text: String
    var laneSlot: Int?
    @Environment(\.palette) private var p

    init(_ text: String, laneSlot: Int? = nil) {
        self.text = text
        self.laneSlot = laneSlot
    }

    var body: some View {
        HStack(spacing: 12) {
            if laneSlot != nil { LaneDot(slot: laneSlot, size: 14) }
            Text(text)
                .font(.custom("NewsreaderRoman-SemiBold", size: 34, relativeTo: .largeTitle))
                .tracking(-0.5)
                .foregroundStyle(Color(hex: p.text))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .listRowInsets(EdgeInsets(top: 4, leading: 20, bottom: 12, trailing: 20))
        .listRowBackground(Color.clear)
        .listRowSeparator(.hidden)
    }
}

extension View {
    /// Keeps the title for accessibility and the back button's label, without drawing it.
    func serifScreen(_ title: String) -> some View {
        navigationTitle(title)
            .toolbarTitleDisplayMode(.inline)
            .toolbar(removing: .title)
    }
}
