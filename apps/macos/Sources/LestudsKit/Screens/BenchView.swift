// Bench, ported from crates/lestuds-desktop/src/bench.rs onto the real `BenchState`.
import SwiftUI

/// The list below the hero as the divider-and-rows sequence Rust describes.
enum BenchEntry: Hashable {
    case divider
    case row(BenchRowState)

    static func plan(_ bench: BenchState) -> [BenchEntry] {
        var out: [BenchEntry] = []
        for (index, row) in bench.rows.enumerated() {
            if bench.otherLanesBefore == index { out.append(.divider) }
            out.append(.row(row))
        }
        return out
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
    /// Short window: smaller heading, tighter gaps, one-line guide.
    @State private var compact = false

    nonisolated static func isCompact(height: CGFloat) -> Bool { height < Chrome.benchCompactHeight }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    heading
                    if let guide = bench.guide { guideNote(guide).padding(.top, compact ? 8 : 16) }
                    lanes.padding(.top, compact ? 10 : 20)
                    if let hero = bench.hero { heroCard(hero).padding(.top, compact ? 8 : 14) }
                    // With only the hero left there is nothing to list: no heading, no empty panel.
                    if Self.showsList(bench) {
                        if let then = bench.thenLabel {
                            Caps(label: then, colour: Color(hex: p.text)).padding(.top, 22).padding(.horizontal, 14)
                        }
                        list.padding(.top, bench.thenLabel == nil ? 22 : 8)
                    }
                }
                .frame(maxWidth: 880)
                .padding(.horizontal, 24)
                .padding(.top, compact ? 6 : 12)
                // Room for the last row to scroll fully clear of the pinned footer.
                .padding(.bottom, 40)
                .frame(maxWidth: .infinity)
            }
            .scrollIndicators(.automatic)
            // A short fade so rows dim into the footer instead of sliding under it.
            .overlay(alignment: .bottom) {
                LinearGradient(
                    colors: [Color(hex: p.ground).opacity(0), Color(hex: p.ground)],
                    startPoint: .top, endPoint: .bottom
                )
                .frame(height: 20)
                .allowsHitTesting(false)
            }
            // The footer stays in view at every moment instead of scrolling away below the list.
            VStack(spacing: 0) {
                HintLine(keys: bench.hints, more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") {
                    store.send(.toggleShortcuts)
                })
                if !bench.footer.isEmpty || bench.footerAction != nil {
                    HStack(spacing: 4) {
                        Text(bench.footer).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        if let action = bench.footerAction {
                            TextButton(label: action.label, id: "bench-footer-show") {
                                if let place = PlaceChoice(rawValue: action.place) { store.send(.setPlace(place)) }
                            }
                        }
                    }
                    .padding(.bottom, 8)
                }
            }
            .frame(maxWidth: .infinity)
            .background(Color(hex: p.ground))
            .overlay(alignment: .top) { Rectangle().fill(Color(hex: p.hairline)).frame(height: 1) }
        }
        .onGeometryChange(for: Bool.self) { Self.isCompact(height: $0.size.height) } action: { compact = $0 }
        .accessibilityIdentifier("screen-bench")
    }

    // MARK: Heading

    /// "15 minutes at the *desk*" at one size.
    private func headline(size: CGFloat) -> some View {
        let italic = Text(bench.sentencePlace)
            .font(.custom(Ty.heading.with(italic: true).postScriptName, fixedSize: size))
        return Text("\(bench.sentenceLead)\(italic)")
            .ty(Ty.heading.with(size: size, line: size * 1.1))
            .foregroundStyle(Color(hex: p.text))
    }

    private var momentCaption: some View {
        // The lead carries its own spaces (" · change with "), so the separator
        // sits evenly between the time and the key chip.
        HStack(spacing: 0) {
            Text(bench.momentLabel).ty(Ty.meta.with(weight: 600))
            Text(bench.momentKeyLead).ty(Ty.meta.with(weight: 500))
            KeyChip(label: bench.momentKey, kind: .ground)
        }
        .lineLimit(1)
        .fixedSize(horizontal: true, vertical: false)
        .foregroundStyle(Color(hex: bench.momentFromCalendar ? p.starText : p.muted))
        .padding(.top, compact ? 2 : 8)
    }

    private var pickers: some View {
        HStack(spacing: 10) {
            SegTrack {
                ForEach(bench.minutesOptions, id: \.label) { option in
                    Segment(label: option.label, active: option.active, id: "minutes-\(option.label)") {
                        store.send(.setMinutes(UInt32(option.value)))
                    }
                }
            }
            SegTrack {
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
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .bottom, spacing: compact ? 16 : 24) {
                VStack(alignment: .leading, spacing: 0) {
                    headline(size: compact ? 28 : 40).fixedSize(horizontal: true, vertical: false)
                    momentCaption
                }
                Spacer(minLength: 0)
                pickers
            }
            VStack(alignment: .leading, spacing: compact ? 6 : 12) {
                VStack(alignment: .leading, spacing: 0) {
                    headline(size: compact ? 24 : 34).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                    momentCaption
                }
                pickers
            }
        }
    }

    // MARK: Explainer

    /// The one-time note on how the Bench works: quiet text on a faint surface, with a
    /// plain "Got it" that dismisses it for good.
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
        .padding(.leading, 14)
        .padding(.trailing, 4)
        .padding(.vertical, 8)
        .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("bench-guide")
    }

    // MARK: Lanes

    private var lanes: some View {
        HStack(alignment: .top, spacing: 6) {
            Wrap(spacing: 6, lineSpacing: 6) {
                Pressable(id: "lane-all", action: { store.send(.setLane(nil)) }) {
                    LaneTabFace(focus: false, chosen: bench.allLanesChosen) { Text(bench.allLanesLabel) }
                }
                ForEach(bench.lanes, id: \.id) { lane in
                    Pressable(id: "lane-\(lane.name)", action: { store.send(.setLane(lane.id)) }) {
                        LaneTabFace(focus: lane.isFocus, chosen: lane.chosen) {
                            HStack(spacing: 8) {
                                if lane.isFocus { Text("★").foregroundStyle(Color(hex: p.star)) }
                                Text(lane.name)
                                Text("\(lane.count)")
                                    .ty(Ty.label.with(size: 12, line: 16, weight: 500))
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
            .frame(height: 40)
        }
    }

    // MARK: Hero

    private func heroCard(_ hero: BenchHeroState) -> some View {
        VStack(alignment: .leading, spacing: compact ? 8 : 12) {
            HStack(spacing: 12) {
                Caps(label: bench.upNextLabel, colour: Color(hex: p.text))
                Caps(label: hero.mediumCaps, colour: p.mediumColour(hero.medium))
                Caps(label: hero.sectionTag, colour: Color(hex: hero.inFocus ? p.starText : p.muted))
                if let state = hero.stateCaps {
                    Caps(label: state, colour: Color(hex: p.muted))
                }
                if let status = hero.statusLine {
                    Text(status).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                }
                if let label = hero.fitLabel {
                    Spacer(minLength: 0)
                    HStack(spacing: 10) {
                        Text(label).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        if let fraction = hero.fitFraction {
                            Bar(width: 120, height: 6, fraction: fraction, track: p.inset1)
                        }
                    }
                }
            }
            Text(hero.title.noHyphenBreak).ty(Ty.display).foregroundStyle(Color(hex: p.text))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 10) {
                controls(id: hero.id, openLabel: hero.openLabel, primary: true, canReorder: hero.canReorder)
                if let spare = hero.spareLabel {
                    Spacer(minLength: 0)
                    Text(spare).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                }
            }
            .padding(.top, compact ? 10 : 22)
        }
        .padding(.horizontal, compact ? 24 : 32)
        .padding(.top, compact ? 16 : 26)
        .padding(.bottom, compact ? 16 : 24)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(HeroBackground())
        .contentShape(Rectangle())
        .onTapGesture { store.send(.selectBench(hero.id)) }
        .accessibilityIdentifier("bench-hero")
    }

    /// The one filled pill is the hero's Open; a selected row's controls are all quiet.
    private func controls(id: ItemId, openLabel: String, primary: Bool, canReorder: Bool) -> some View {
        HStack(spacing: 4) {
            if primary {
                PillButton(label: openLabel, small: false, key: "↵", id: "open") { store.send(.openItem(id)) }
                    .padding(.trailing, 8)
            } else {
                TextButton(label: openLabel, key: "↵", id: "open") { store.send(.openItem(id)) }
            }
            TextButton(label: bench.doneLabel, tone: .text, key: "x", id: "done") { store.send(.completeItem(id)) }
            TextButton(label: bench.snoozeLabel, tone: .text, key: "s", id: "snooze") { store.send(.snoozeItem(id)) }
            if canReorder {
                IconButton(symbol: "arrow.up", label: bench.moveUpLabel, id: "move-up") {
                    store.send(.moveItem(id: id, direction: .up))
                }
                IconButton(symbol: "arrow.down", label: bench.moveDownLabel, id: "move-down") {
                    store.send(.moveItem(id: id, direction: .down))
                }
            }
        }
    }

    // MARK: List

    /// Whether the "Then" list has anything to show: rows, or the empty-moment message.
    nonisolated static func showsList(_ bench: BenchState) -> Bool {
        bench.emptyMessage != nil || !BenchEntry.plan(bench).isEmpty
    }

    private var list: some View {
        VStack(spacing: 4) {
            if let message = bench.emptyMessage {
                Text(message)
                    .ty(Ty.body).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(24)
            }
            ForEach(Array(BenchEntry.plan(bench).enumerated()), id: \.offset) { _, entry in
                switch entry {
                case .divider:
                    Caps(label: bench.otherLanesLabel, colour: Color(hex: p.muted))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        .overlay(alignment: .top) { Rectangle().fill(Color(hex: p.hairline)).frame(height: 1) }
                case .row(let row):
                    listRow(row)
                }
            }
        }
        .padding(8)
        .panel()
    }

    /// One layout at every moment: medium, title (with a state only when it is not the
    /// default), lane, then the minutes with their coverage bar directly beneath. The bar's
    /// slot is always reserved so rows line up whether or not the moment has a length.
    private func listRow(_ row: BenchRowState) -> some View {
        // A plain tap, not a Button: the controls inside are Buttons themselves.
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                Caps(label: row.mediumCaps, colour: p.mediumColour(row.medium))
                    .frame(width: 76, alignment: .leading)
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Text(row.title.noHyphenBreak).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                        .fixedSize(horizontal: false, vertical: true)
                    if let status = row.status {
                        StatusChip(label: status, reading: row.reading, onSelected: row.selected)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Text(row.section).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    .frame(width: 84, alignment: .leading)
                VStack(alignment: .trailing, spacing: 4) {
                    Text(row.estimate).ty(Ty.meta).foregroundStyle(Color(hex: p.text))
                    Group {
                        if let coverage = row.coverage {
                            Bar(width: 72, height: 4, fraction: coverage, track: p.inset1)
                        } else {
                            Color.clear.frame(width: 72, height: 4)
                        }
                    }
                    .help(row.coverageHelp ?? "")
                }
                .frame(width: 72, alignment: .trailing)
            }
            if row.selected {
                controls(id: row.id, openLabel: bench.rowOpenLabel, primary: false, canReorder: row.canReorder)
                    .padding(.leading, 76 + 12 - 10)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .modifier(RowBackground(selected: row.selected))
        .onTapGesture { store.send(.selectBench(row.id)) }
        .accessibilityIdentifier("bench-row")
    }
}

private struct LaneTabFace<Content: View>: View {
    let focus: Bool
    let chosen: Bool
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        content
            .ty(Ty.label.with(size: 15, line: 22))
            .foregroundStyle(Color(hex: focus || chosen ? p.text : p.muted))
            .padding(.horizontal, 16)
            .frame(height: 40)
            .background {
                let shape = RoundedRectangle(cornerRadius: Radius.lg)
                ZStack {
                    if chosen { ShadowStack(elevation: .ep, corner: Radius.lg) }
                    if focus {
                        shape.fill(Color(hex: p.focusTint))
                    } else if chosen {
                        shape.fill(Color(hex: p.raised))
                    } else if hover {
                        shape.fill(Color(hex: p.hover(.l0)))
                    }
                }
            }
            .contentShape(Rectangle())
            .onHover { hover = $0 }
    }
}
