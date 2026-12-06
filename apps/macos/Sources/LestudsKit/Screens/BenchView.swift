// The Bench as a departure board: one ruled table of items for the current moment, the one
// that fits now boarding under the lamp. Every word comes from Rust's `BenchState`.
import SwiftUI

/// The board as the divider-and-rows sequence Rust describes.
enum BenchEntry: Hashable {
    /// A caps caption row: "Other lanes" within the fitting rows, "Longer than…" before the later ones.
    case divider(String)
    case row(BoardRowState)

    static func plan(_ bench: BenchState) -> [BenchEntry] {
        var out: [BenchEntry] = []
        for (index, row) in bench.board.enumerated() {
            if bench.otherLanesBefore == index { out.append(.divider(bench.otherLanesLabel)) }
            if bench.laterBefore == index { out.append(.divider(bench.laterLabel)) }
            out.append(.row(row))
        }
        return out
    }

    /// A stable identity so rows settle (not rebuild) when the moment changes.
    var key: String {
        switch self {
        case .divider(let label): "divider-\(label)"
        case .row(let row): row.id.raw
        }
    }
}

/// Which columns the board draws at a window width, and how wide each is. Below the wide
/// layout Place goes first, then Kind, then Lane; the Fits, Title and Status columns stay.
/// Only the widest layout has room for the move buttons beside the actions.
struct BoardLayout: Equatable {
    var showsLane = true
    var showsKind = true
    var showsPlace = true
    var fits: CGFloat = 110
    var lane: CGFloat = 140
    var kind: CGFloat = 130
    var place: CGFloat = 130
    var status: CGFloat = 400
    /// The board's leading and trailing page inset.
    var inset: CGFloat = 48
    /// Below the widest layout the action chips shrink to their keys; the words are the tooltip.
    var keyOnlyActions = false

    nonisolated static func forWidth(_ width: CGFloat) -> BoardLayout {
        if width >= 1240 { return BoardLayout() }
        if width >= 980 {
            return BoardLayout(showsPlace: false, fits: 100, lane: 120, kind: 100, status: 332, inset: 40, keyOnlyActions: true)
        }
        if width >= 820 {
            return BoardLayout(showsKind: false, showsPlace: false, fits: 100, lane: 120, status: 332, inset: 32, keyOnlyActions: true)
        }
        return BoardLayout(showsLane: false, showsKind: false, showsPlace: false, fits: 90, status: 332, inset: 24, keyOnlyActions: true)
    }
}

extension Palette {
    fileprivate func mediumColour(_ medium: Medium) -> Color {
        let hex: UInt32 = switch medium {
        case .article: article
        case .video: video
        case .paper: paper
        case .book: book
        case .project: project
        }
        return Color(hex: hex)
    }
}

struct BenchView: View {
    let store: AppStore
    let bench: BenchState
    @Environment(\.palette) private var p
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Short or narrow window: smaller heading, tighter gaps, one-line guide.
    @State private var compact = false
    @State private var layout = BoardLayout()

    nonisolated static func isCompact(height: CGFloat) -> Bool { height < Chrome.benchCompactHeight }

    /// The heading shrinks with a short window or a narrow one.
    nonisolated static func isNarrow(width: CGFloat) -> Bool { width < 980 }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    heading
                    if let guide = bench.guide { guideNote(guide).padding(.top, compact ? 8 : 14) }
                    lanes.padding(.top, compact ? 10 : 16)
                    board.padding(.top, compact ? 14 : 22)
                }
                .padding(.horizontal, layout.inset)
                .padding(.top, compact ? 14 : 28)
                // Room for the last row to scroll fully clear of the pinned footer.
                .padding(.bottom, 32)
                .frame(maxWidth: .infinity)
            }
            .scrollIndicators(.automatic)
            // A short fade so rows dim into the footer instead of sliding under it.
            .overlay(alignment: .bottom) {
                LinearGradient(
                    colors: [Color(hex: p.ground).opacity(0), Color(hex: p.ground)],
                    startPoint: .top, endPoint: .bottom
                )
                .frame(height: 16)
                .allowsHitTesting(false)
            }
            footer
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            compact = Self.isCompact(height: size.height) || Self.isNarrow(width: size.width)
            layout = BoardLayout.forWidth(size.width)
        }
        .accessibilityIdentifier("screen-bench")
    }

    // MARK: Footer

    /// The footer stays in view at every moment: rule, hints with bold keys, the shortcuts link
    /// trailing, then the counts line and its "Show on" action.
    private var footer: some View {
        VStack(spacing: 0) {
            HintLine(
                keys: bench.hints,
                more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") { store.send(.toggleShortcuts) },
                pinned: true, inset: layout.inset)
            if !bench.footer.isEmpty || bench.footerAction != nil {
                HStack(spacing: 4) {
                    Text(bench.footer).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    if let action = bench.footerAction {
                        TextButton(label: action.label, id: "bench-footer-show") {
                            if let place = PlaceChoice(rawValue: action.place) { store.send(.setPlace(place)) }
                        }
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, layout.inset)
                .padding(.bottom, 8)
            }
        }
        .frame(maxWidth: .infinity)
        .background(Color(hex: p.ground))
    }

    // MARK: Heading

    /// The moment sentence: the board's title, one weight, no italic.
    private func headline(size: CGFloat, line: CGFloat) -> some View {
        Text(bench.sentenceLead + bench.sentencePlace)
            .ty(Ty.board.with(size: size, line: line))
            .foregroundStyle(Color(hex: p.text))
    }

    /// Drawn only when the moment's source adds something (a calendar moment), in the calendar tint.
    @ViewBuilder private var momentCaption: some View {
        if let caption = bench.momentCaption {
            Text(caption).ty(Ty.meta.with(weight: 600))
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .foregroundStyle(Color(hex: p.starText))
                .padding(.top, compact ? 2 : 6)
        }
    }

    /// A control with its caption above: the keys bold and off-white, the caption muted.
    private func controlGroup<Track: View>(
        keys: String, caption: String, @ViewBuilder track: () -> Track
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HintText(
                hint: HintState(key: keys, action: caption),
                style: Ty.meta.with(size: 11, line: 14, weight: 400), keyColour: Color(hex: p.text))
                .foregroundStyle(Color(hex: p.muted))
                .padding(.leading, 2)
            SegTrack { track() }
        }
    }

    private var pickers: some View {
        HStack(alignment: .bottom, spacing: 20) {
            controlGroup(keys: bench.minutesKey, caption: bench.minutesCaption) {
                ForEach(bench.minutesOptions, id: \.label) { option in
                    Segment(label: option.label, active: option.active, id: "minutes-\(option.label)") {
                        store.send(.setMinutes(UInt32(option.value)))
                    }
                }
            }
            controlGroup(keys: bench.placeKeys.joined(separator: "/"), caption: bench.placeCaption) {
                ForEach(bench.placeOptions, id: \.label) { option in
                    Segment(label: option.label, active: option.active, id: "place-\(option.value)") {
                        if let place = PlaceChoice(rawValue: option.value) { store.send(.setPlace(place)) }
                    }
                }
            }
        }
        .fixedSize()
    }

    /// Wide: the sentence and the pickers share a line. Narrow: the pickers drop below a
    /// smaller sentence that may take two lines, never three.
    private var heading: some View {
        let big: (CGFloat, CGFloat) = compact ? (26, 32) : (32, 38)
        return ViewThatFits(in: .horizontal) {
            HStack(alignment: .bottom, spacing: 24) {
                VStack(alignment: .leading, spacing: 0) {
                    headline(size: big.0, line: big.1).fixedSize(horizontal: true, vertical: false)
                    momentCaption
                }
                Spacer(minLength: 0)
                pickers
            }
            VStack(alignment: .leading, spacing: compact ? 8 : 14) {
                VStack(alignment: .leading, spacing: 0) {
                    headline(size: 26, line: 32).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    momentCaption
                }
                pickers
            }
        }
    }

    // MARK: Explainer

    /// The one-time note on how the Bench works: a plain muted line with a "Got it" that
    /// dismisses it for good.
    private func guideNote(_ guide: BenchGuideState) -> some View {
        HStack(alignment: .center, spacing: 12) {
            Text(guide.text)
                .ty(Ty.body.with(size: 14, line: 20))
                .foregroundStyle(Color(hex: p.muted))
                .lineLimit(compact ? 1 : nil)
                .truncationMode(.tail)
                .frame(maxWidth: .infinity, alignment: .leading)
            TextButton(label: guide.dismissLabel, id: "bench-guide-dismiss") { store.send(.dismissBenchGuide) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("bench-guide")
    }

    // MARK: Lanes

    /// One quiet line under the head: lane filters, then the lane buttons.
    private var lanes: some View {
        HStack(alignment: .top, spacing: 6) {
            Wrap(spacing: 4, lineSpacing: 4) {
                Pressable(id: "lane-all", action: { store.send(.setLane(nil)) }) {
                    LaneChipFace(focus: false, chosen: bench.allLanesChosen) { Text(bench.allLanesLabel) }
                }
                ForEach(bench.lanes, id: \.id) { lane in
                    Pressable(id: "lane-\(lane.name)", action: { store.send(.setLane(lane.id)) }) {
                        LaneChipFace(focus: lane.isFocus, chosen: lane.chosen) {
                            HStack(spacing: 6) {
                                if lane.isFocus {
                                    Image(systemName: "star.fill").font(.system(size: 10, weight: .semibold))
                                        .foregroundStyle(Color(hex: p.star))
                                }
                                Text(lane.name)
                                Text("\(lane.count)")
                                    .ty(Ty.meta.with(weight: 400)).monospacedDigit()
                                    .foregroundStyle(Color(hex: lane.isFocus ? p.starText : p.muted))
                            }
                        }
                    }
                }
            }
            HStack(spacing: 0) {
                TextButton(label: bench.nextLaneLabel, tone: .muted, id: "cycle-section") { store.send(.cycleLane) }
                TextButton(label: bench.focusButtonLabel, tone: .muted, key: "f", id: "focus-lane") { store.send(.toggleFocus) }
            }
            .fixedSize()
        }
    }

    // MARK: Board

    private var rule: some View { Rectangle().fill(Color(hex: p.hairlineGround)).frame(height: 1) }

    private var board: some View {
        let rowTransition: AnyTransition = reduceMotion
            ? .opacity : .opacity.combined(with: .offset(y: 4))
        return VStack(spacing: 0) {
            rule
            columnHeads
            rule
            if let message = bench.emptyMessage {
                Text(message)
                    .ty(Ty.body).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16).padding(.vertical, 24)
                rule
            }
            // Rows settle: the moment changing cross-fades them in with a 4 pt rise, ease-out.
            let entries = BenchEntry.plan(bench)
            VStack(spacing: 0) {
                ForEach(entries, id: \.key) { entry in
                    VStack(spacing: 0) {
                        switch entry {
                        case .divider(let label):
                            Text(label).ty(Ty.column).foregroundStyle(Color(hex: p.muted))
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 16).frame(height: 36)
                        case .row(let row):
                            boardRow(row)
                        }
                        rule
                    }
                    .transition(rowTransition)
                }
            }
            .animation(.easeOut(duration: 0.18), value: entries.map(\.key))
        }
        .accessibilityElement(children: .contain)
    }

    private func head(_ label: String, width: CGFloat? = nil, trailing: Bool = false) -> some View {
        Text(label).textCase(.uppercase).ty(Ty.column)
            .foregroundStyle(Color(hex: p.muted))
            .lineLimit(1)
            .padding(.horizontal, 16)
            .frame(width: width, alignment: trailing ? .trailing : .leading)
            .frame(maxWidth: width == nil ? .infinity : nil, alignment: trailing ? .trailing : .leading)
    }

    private var columnHeads: some View {
        HStack(spacing: 0) {
            head(bench.columns.fits, width: layout.fits)
            head(bench.columns.title)
            if layout.showsLane { head(bench.columns.lane, width: layout.lane) }
            if layout.showsKind { head(bench.columns.kind, width: layout.kind) }
            if layout.showsPlace { head(bench.columns.place, width: layout.place) }
            head(bench.columns.status, width: layout.status, trailing: true)
        }
        .frame(height: 36)
    }

    private func boardRow(_ row: BoardRowState) -> some View {
        let later = row.status == .later
        let ink = Color(hex: later ? p.muted : p.text)
        let secondary = Color(hex: later ? p.muted : p.secondary)
        let titleStyle = Ty.body.with(size: 16, line: 22, weight: 500)
        return HStack(spacing: 0) {
            Text(row.fits).ty(Ty.body.with(size: 18, line: 24, weight: 600)).monospacedDigit()
                .foregroundStyle(ink)
                .padding(.horizontal, 16)
                .frame(width: layout.fits, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title).ty(titleStyle).foregroundStyle(ink)
                    .lineLimit(1).truncationMode(.tail)
                if let sub = row.sub {
                    Text(sub).ty(Ty.meta.with(size: 12, line: 16, weight: 400)).monospacedDigit()
                        .foregroundStyle(Color(hex: p.muted))
                        .lineLimit(1).truncationMode(.tail)
                }
            }
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            if layout.showsLane {
                HStack(spacing: 6) {
                    if row.inFocus {
                        Image(systemName: "star.fill").font(.system(size: 10, weight: .semibold))
                            .foregroundStyle(Color(hex: p.star))
                    }
                    Text(row.lane).ty(Ty.body.with(size: 14, line: 20, weight: 400)).lineLimit(1)
                }
                .foregroundStyle(secondary)
                .padding(.horizontal, 16)
                .frame(width: layout.lane, alignment: .leading)
            }
            if layout.showsKind {
                Text(row.kind).ty(Ty.body.with(size: 14, line: 20, weight: 500)).lineLimit(1)
                    .foregroundStyle(later ? Color(hex: p.muted) : p.mediumColour(row.medium))
                    .padding(.horizontal, 16)
                    .frame(width: layout.kind, alignment: .leading)
            }
            if layout.showsPlace {
                Text(row.place).ty(Ty.body.with(size: 14, line: 20, weight: 400)).lineLimit(1)
                    .foregroundStyle(secondary)
                    .padding(.horizontal, 16)
                    .frame(width: layout.place, alignment: .leading)
            }
            statusCell(row)
                .padding(.horizontal, 16)
                .frame(width: layout.status, alignment: .trailing)
        }
        .frame(height: row.boarding ? 76 : 64)
        .modifier(BoardRowBackground(boarding: row.boarding, selected: row.selected))
        .overlay(alignment: .leading) {
            // The lamp: a square strip the full height of the row, only ever on the boarding row.
            if row.boarding { Rectangle().fill(Color(hex: p.lamp)).frame(width: 6) }
        }
        .contentShape(Rectangle())
        .simultaneousGesture(TapGesture(count: 2).onEnded { store.send(.openItem(row.id)) })
        .simultaneousGesture(TapGesture().onEnded { store.send(.selectBench(row.id)) })
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(row.boarding ? "bench-boarding" : "bench-row")
    }

    /// The Status cell: the chip, or the selected row's own actions in its place. The boarding
    /// row keeps its Now chip beside them. Move buttons give way when the cell is tight.
    private func statusCell(_ row: BoardRowState) -> some View {
        ViewThatFits(in: .horizontal) {
            statusContent(row, moves: true, progress: true)
            statusContent(row, moves: false, progress: true)
            statusContent(row, moves: false, progress: false)
        }
    }

    private func statusContent(_ row: BoardRowState, moves: Bool, progress showsProgress: Bool) -> some View {
        HStack(spacing: 6) {
            if showsProgress, let progress = row.progressLabel {
                Text(progress).ty(Ty.body.with(size: 14, line: 20, weight: 600)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.secondary))
                    .padding(.trailing, 4)
            }
            if row.boarding || !row.selected {
                StatusPill(status: row.status, label: row.statusLabel)
                    .padding(.trailing, row.selected ? 2 : 0)
            }
            if row.selected {
                ActionChip(hint: bench.rowActions.open, label: row.openLabel, keyOnly: layout.keyOnlyActions, id: "open") {
                    store.send(.openItem(row.id))
                }
                ActionChip(hint: bench.rowActions.done, label: bench.doneLabel, keyOnly: layout.keyOnlyActions, id: "done") {
                    store.send(.completeItem(row.id))
                }
                ActionChip(hint: bench.rowActions.snooze, label: bench.snoozeLabel, keyOnly: layout.keyOnlyActions, id: "snooze") {
                    store.send(.snoozeItem(row.id))
                }
                if moves && row.canReorder {
                    IconButton(symbol: "arrow.up", label: bench.moveUpLabel, id: "move-up") {
                        store.send(.moveItem(id: row.id, direction: .up))
                    }
                    IconButton(symbol: "arrow.down", label: bench.moveDownLabel, id: "move-down") {
                        store.send(.moveItem(id: row.id, direction: .down))
                    }
                }
            }
        }
        .fixedSize()
    }
}

/// The row's fill: the boarding row is lit, a selected row is tinted, others wash on hover.
private struct BoardRowBackground: ViewModifier {
    let boarding: Bool
    let selected: Bool
    @Environment(\.palette) private var p
    @State private var hover = false

    func body(content: Content) -> some View {
        let fill: Color =
            boarding ? Color(hex: p.boarding)
            : selected ? Color(hex: p.selected)
            : hover ? Color(hex: p.hover(.l0)) : .clear
        content
            .background(fill)
            .onHover { hover = $0 }
    }
}

/// Now (the lamp), Fits (outlined, light text) or Later (outlined, muted).
private struct StatusPill: View {
    let status: BoardStatus
    let label: String
    @Environment(\.palette) private var p

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.xs)
        Text(label).textCase(.uppercase)
            .ty(Ty.caps.with(weight: 700))
            .foregroundStyle(Color(hex: ink))
            .padding(.horizontal, 10)
            .frame(height: 24)
            .background { if status == .now { shape.fill(Color(hex: p.lamp)) } }
            .overlay { if status != .now { shape.strokeBorder(Color(hex: p.outline), lineWidth: 1) } }
            .fixedSize()
    }

    private var ink: UInt32 {
        switch status {
        case .now: p.onLamp
        case .fits: p.text
        case .later: p.muted
        }
    }
}

/// A quiet action chip: the key bold, the action regular, 28 pt tall with a 1 pt border.
private struct ActionChip: View {
    let hint: HintState
    /// The action's full name for VoiceOver.
    let label: String
    /// Draw the key alone; the action's words become the tooltip.
    let keyOnly: Bool
    let id: String
    let action: () -> Void

    var body: some View {
        Pressable(id: id, action: action) { ActionChipFace(hint: hint, keyOnly: keyOnly) }
            .focusEffectDisabled()
            .accessibilityLabel(label)
            .help(keyOnly ? hint.action : "")
    }
}

private struct ActionChipFace: View {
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
                    keyColour: Color(hex: p.text))
            }
        }
            .foregroundStyle(Color(hex: p.text))
            .padding(.horizontal, keyOnly ? 10 : 9)
            .frame(minWidth: keyOnly ? 32 : nil)
            .frame(height: 28)
            .background(shape.fill(Color(hex: pressed ? p.pressed(.l0) : hover ? p.hover(.l1) : p.inset1)))
            .overlay(shape.strokeBorder(Color(hex: p.outline), lineWidth: 1))
            .overlay { if focused { shape.strokeBorder(Color(hex: p.accent), lineWidth: 2) } }
            .contentShape(shape)
            .onHover { hover = $0 }
            .fixedSize()
    }
}

private struct LaneChipFace<Content: View>: View {
    let focus: Bool
    let chosen: Bool
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.sm)
        content
            .ty(Ty.label.with(size: 13, line: 18, weight: chosen ? 600 : 500))
            .foregroundStyle(Color(hex: focus || chosen ? p.text : p.muted))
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
