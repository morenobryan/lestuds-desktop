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

    var body: some View {
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 0) {
                heading
                lanes.padding(.top, 20)
                if let hero = bench.hero { heroCard(hero).padding(.top, 14) }
                thenLine.padding(.top, 22).padding(.horizontal, 14)
                list.padding(.top, 8)
                HintLine(keys: bench.hints)
                Text(bench.footer).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity)
            }
            .frame(maxWidth: 880)
            .padding(.horizontal, 24)
            .padding(.top, 12)
            .padding(.bottom, 8)
            .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.automatic)
        .accessibilityIdentifier("screen-bench")
    }

    // MARK: Heading

    private var heading: some View {
        HStack(alignment: .bottom, spacing: 24) {
            VStack(alignment: .leading, spacing: 0) {
                let italic = Text(bench.sentencePlace)
                    .font(.custom(Ty.heading.with(italic: true).postScriptName, fixedSize: 40))
                Text("\(bench.sentenceLead)\(italic)")
                    .ty(Ty.heading)
                    .foregroundStyle(Color(hex: p.text))
                HStack(spacing: 8) {
                    Text(bench.momentLabel).ty(Ty.meta.with(weight: 600))
                    KeyChip(label: bench.momentKey, kind: .ground)
                }
                .foregroundStyle(Color(hex: bench.momentFromCalendar ? p.starText : p.muted))
                .padding(.top, 8)
            }
            Spacer(minLength: 0)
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
    }

    // MARK: Lanes

    private var lanes: some View {
        HStack(spacing: 6) {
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
            Spacer(minLength: 0)
            PillButton(label: bench.nextLaneLabel, id: "cycle-section") { store.send(.cycleLane) }
            PillButton(label: bench.focusButtonLabel, key: "f", id: "focus-lane") { store.send(.toggleFocus) }
        }
    }

    // MARK: Hero

    private func heroCard(_ hero: BenchHeroState) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                Caps(label: bench.upNextLabel, colour: Color(hex: p.text))
                Caps(label: hero.mediumCaps, colour: p.mediumColour(hero.medium))
                Caps(label: hero.sectionTag, colour: Color(hex: hero.inFocus ? p.starText : p.muted))
                Text(hero.statusLine).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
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
            .padding(.top, 22)
        }
        .padding(.horizontal, 32)
        .padding(.top, 26)
        .padding(.bottom, 24)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(HeroBackground())
        .contentShape(Rectangle())
        .onTapGesture { store.send(.selectBench(hero.id)) }
        .accessibilityIdentifier("bench-hero")
    }

    private func controls(id: ItemId, openLabel: String, primary: Bool, canReorder: Bool) -> some View {
        // GPUI's wrapped row starts items at the top: the primary button is taller than the rest.
        HStack(alignment: .top, spacing: 8) {
            PillButton(label: openLabel, kind: primary ? .primary : .secondary, small: !primary, key: "↵", id: "open") {
                store.send(.openItem(id))
            }
            PillButton(label: bench.doneLabel, key: "x", id: "done") { store.send(.completeItem(id)) }
            PillButton(label: bench.snoozeLabel, key: "s", id: "snooze") { store.send(.snoozeItem(id)) }
            if canReorder {
                PillButton(label: "↑", id: "move-up") { store.send(.moveItem(id: id, direction: .up)) }
                PillButton(label: "↓", id: "move-down") { store.send(.moveItem(id: id, direction: .down)) }
            }
        }
    }

    // MARK: List

    private var thenLine: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Caps(label: bench.thenLabel, colour: Color(hex: p.text))
            Text(bench.thenNote).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
        }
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

    private func listRow(_ row: BenchRowState) -> some View {
        // A plain tap, not a Button: the controls inside are Buttons themselves.
        VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 12) {
                    Caps(label: row.mediumCaps, colour: p.mediumColour(row.medium))
                        .frame(width: 76, alignment: .leading)
                    Text(row.title.noHyphenBreak).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                        .frame(minWidth: 180, maxWidth: .infinity, alignment: .leading)
                    Text(row.section).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        .frame(width: 100, alignment: .leading)
                    StatusChip(label: row.status, reading: row.reading, onSelected: row.selected)
                    VStack(alignment: .trailing, spacing: 4) {
                        Text(row.estimate).ty(Ty.meta).foregroundStyle(Color(hex: p.text))
                        if let coverage = row.coverage {
                            Bar(width: 72, height: 4, fraction: coverage, track: p.inset1)
                        }
                    }
                }
                if row.selected {
                    controls(id: row.id, openLabel: bench.rowOpenLabel, primary: false, canReorder: row.canReorder)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 6)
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
