// Bench, ported from crates/lestuds-desktop/src/bench.rs.
import SwiftUI

struct BenchView: View {
    @Bindable var model: BenchModel
    @Environment(\.palette) private var p

    var body: some View {
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 0) {
                heading
                lanes.padding(.top, 20)
                if let first = model.visible.first { hero(first).padding(.top, 14) }
                thenLine.padding(.top, 22).padding(.horizontal, 14)
                list.padding(.top, 8)
                hints
                Text("\(model.excluded) excluded by place · \(model.snoozed) snoozed")
                    .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity)
            }
            .frame(maxWidth: 880)
            .padding(.horizontal, 24)
            .padding(.top, 12)
            .padding(.bottom, 8)
            .frame(maxWidth: .infinity)
        }
        .scrollIndicators(.automatic)
    }

    // MARK: Heading

    private var heading: some View {
        HStack(alignment: .bottom, spacing: 24) {
            VStack(alignment: .leading, spacing: 0) {
                let (lead, place) = model.sentence
                let italic = Text(place).font(.custom(Ty.heading.with(italic: true).postScriptName, fixedSize: 40))
                Text("\(lead)\(italic)")
                    .ty(Ty.heading)
                    .foregroundStyle(Color(hex: p.text))
                HStack(spacing: 8) {
                    Text(model.minutes.map { "\($0) min" } ?? "60+ min")
                        .ty(Ty.meta.with(weight: 600))
                    KeyChip(label: "1–4", kind: .ground)
                }
                .foregroundStyle(Color(hex: p.muted))
                .padding(.top, 8)
            }
            Spacer(minLength: 0)
            HStack(spacing: 10) {
                SegTrack {
                    ForEach([("5", 5), ("15", 15), ("30", 30), ("60+", nil)] as [(String, Int?)], id: \.0) { label, m in
                        Segment(label: label, active: model.minutes == m) { model.minutes = m; model.reload() }
                    }
                }
                SegTrack {
                    ForEach(Place.allCases, id: \.self) { place in
                        Segment(label: place.rawValue.capitalized, active: model.place == place) { model.place = place; model.reload() }
                    }
                }
            }
            .fixedSize()
        }
    }

    // MARK: Lanes

    private var lanes: some View {
        HStack(spacing: 6) {
            LaneTab(focus: false, chosen: model.laneFilter == nil) { Text("All") }
                .onTapGesture { model.laneFilter = nil }
            ForEach(model.lanes) { lane in
                LaneTab(focus: lane.isFocus, chosen: model.laneFilter == lane.id) {
                    HStack(spacing: 8) {
                        if lane.isFocus { Text("★").foregroundStyle(Color(hex: p.star)) }
                        Text(lane.name)
                        Text("\(model.rows.filter { $0.lane == lane.id }.count)")
                            .ty(Ty.label.with(size: 12, line: 16, weight: 500))
                            .foregroundStyle(Color(hex: lane.isFocus ? p.starText : p.muted))
                    }
                }
                .onTapGesture { model.laneFilter = lane.id }
            }
            Spacer(minLength: 0)
            PillButton(label: "Next lane")
            PillButton(label: "Focus lane", key: "f")
        }
    }

    // MARK: Hero

    private func hero(_ row: Row) -> some View {
        let lane = model.lane(row.lane)
        let inFocus = lane?.isFocus == true
        let sectionTag = (inFocus ? "★ " : "") + (lane?.name.uppercased() ?? "—")
        let fit: (String, Double, String?)? = {
            guard let budget = model.minutes, let est = row.estimate, budget > 0, est > 0 else { return nil }
            let spare = budget - est
            return ("\(est) of your \(budget) min", min(Double(est) / Double(budget), 1), spare > 0 ? "\(spare) min to spare" : nil)
        }()
        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                Caps(label: "UP NEXT", colour: Color(hex: p.text))
                Caps(label: row.medium.label.uppercased(), colour: p.medium(row.medium))
                Caps(label: sectionTag, colour: Color(hex: inFocus ? p.starText : p.muted))
                Text("\(row.state.rawValue) · \(Int(row.progress * 100))%")
                    .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                if let fit {
                    Spacer(minLength: 0)
                    HStack(spacing: 10) {
                        Text(fit.0).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        Bar(width: 120, height: 6, fraction: fit.1, track: p.inset1)
                    }
                }
            }
            Text(row.title).ty(Ty.display).foregroundStyle(Color(hex: p.text))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 10) {
                controls(primaryLabel: row.medium == .article ? "Open in Reader" : "Open", primary: true, canReorder: false)
                if let spare = fit?.2 {
                    Spacer(minLength: 0)
                    Text(spare).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                }
            }
            .padding(.top, 10)
        }
        .padding(.horizontal, 32)
        .padding(.top, 26)
        .padding(.bottom, 24)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(HeroBackground())
        .onTapGesture { model.selected = row.id }
    }

    private func controls(primaryLabel: String, primary: Bool, canReorder: Bool) -> some View {
        HStack(spacing: 8) {
            PillButton(label: primaryLabel, kind: primary ? .primary : .secondary, small: !primary, key: "↵")
            PillButton(label: "Done", small: true, key: "x")
            PillButton(label: "Snooze", small: true, key: "s")
            if canReorder {
                PillButton(label: "↑")
                PillButton(label: "↓")
            }
        }
    }

    // MARK: List

    private var thenLine: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Caps(label: "THEN", colour: Color(hex: p.text))
            Text(model.minutes.map { "bar = what \($0) min covers" } ?? "bar = coverage for this moment")
                .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
        }
    }

    private var list: some View {
        let rest = Array(model.visible.dropFirst())
        let focusId = model.lanes.first(where: \.isFocus)?.id
        let divider = rest.firstIndex { $0.lane != focusId }
        return VStack(spacing: 4) {
            if model.visible.isEmpty {
                Text("Nothing matches this moment. Try a longer break or another place.")
                    .ty(Ty.body).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(24)
            }
            ForEach(Array(rest.enumerated()), id: \.element.id) { index, row in
                if index == divider, index > 0 {
                    Caps(label: "OTHER LANES", colour: Color(hex: p.muted))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 12).padding(.vertical, 8)
                }
                listRow(row)
            }
        }
        .padding(8)
        .panel()
    }

    private func listRow(_ row: Row) -> some View {
        let selected = row.id == model.selected
        let coverage: Double? = {
            guard let budget = model.minutes, let est = row.estimate, budget > 0 else { return nil }
            return min(Double(budget) / Double(est), 1)
        }()
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                Caps(label: row.medium.label.uppercased(), colour: p.medium(row.medium))
                    .frame(width: 76, alignment: .leading)
                Text(row.title).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                    .frame(minWidth: 180, maxWidth: .infinity, alignment: .leading)
                Text(model.lane(row.lane)?.name ?? "—").ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    .frame(width: 100, alignment: .leading)
                StatusChip(label: row.state.rawValue, reading: row.state == .reading, onSelected: selected)
                VStack(alignment: .trailing, spacing: 4) {
                    Text(row.estimate.map { "\($0) min" } ?? "—").ty(Ty.meta).foregroundStyle(Color(hex: p.text))
                    if let coverage { Bar(width: 72, height: 4, fraction: coverage, track: p.inset1) }
                }
            }
            if selected { controls(primaryLabel: "Open", primary: false, canReorder: true) }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 6)
        .modifier(RowBackground(selected: selected))
        .onTapGesture { model.selected = row.id }
    }

    private var hints: some View {
        Wrap(spacing: 22, lineSpacing: 4) {
            ForEach(["j/k move", "⇧J/K reorder", "↵ open", "x done", "s snooze", "f focus lane", "/ lanes",
                     "1–4 time", "d p b place", "i inbox", "u add URL", "⌘K search", "t theme", "e shadows"], id: \.self) {
                Text($0).ty(Ty.meta.with(size: 12, line: 18, weight: 400))
            }
        }
        .foregroundStyle(Color(hex: p.muted))
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity)
    }
}

struct LaneTab<Content: View>: View {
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
                    if focus { shape.fill(Color(hex: p.focusTint)) }
                    else if chosen { shape.fill(Color(hex: p.raised)) }
                    else if hover { shape.fill(Color(hex: p.hover(.l0))) }
                }
            }
            .contentShape(Rectangle())
            .onHover { hover = $0 }
    }
}
