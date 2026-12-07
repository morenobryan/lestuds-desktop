// The keyboard shortcut sheet: a scrim and an overlay card listing every key by screen.
// Every word comes from `ShortcutsState`; the key chips print Rust's key text.
import SwiftUI

struct ShortcutsView: View {
    let store: AppStore
    let sheet: ShortcutsState
    @Environment(\.palette) private var p
    /// Whether more of the list sits below the visible part.
    @State private var moreBelow = false

    var body: some View {
        ZStack {
            Color(hex: p.scrim).opacity(p.scrimAlpha)
                .contentShape(Rectangle())
                .onTapGesture { store.send(.toggleShortcuts) }
                .accessibilityHidden(true)
            BoardPopover(corner: Radius.lg) {
                VStack(alignment: .leading, spacing: 0) {
                    HStack {
                        Text(sheet.title).ty(Ty.board.with(size: 24, line: 30))
                            .foregroundStyle(Color(hex: p.text))
                        Spacer(minLength: 8)
                        IconButton(symbol: "xmark", label: sheet.closeLabel, id: "shortcuts-close") {
                            store.send(.toggleShortcuts)
                        }
                    }
                    .padding(.horizontal, 24).padding(.top, 18).padding(.bottom, 8)
                    GeometryReader { geometry in
                        let count = Self.columnCount(forWidth: geometry.size.width, height: geometry.size.height)
                        ScrollView {
                            HStack(alignment: .top, spacing: 32) {
                                ForEach(Array(Self.columns(sheet.groups, count: count).enumerated()), id: \.offset) { _, column in
                                    VStack(alignment: .leading, spacing: 16) {
                                        ForEach(column, id: \.title) { group in groupView(group) }
                                    }
                                    .frame(maxWidth: .infinity, alignment: .topLeading)
                                }
                            }
                            .padding(.horizontal, 24).padding(.vertical, 12)
                        }
                        .scrollIndicators(.visible)
                        .onScrollGeometryChange(for: Bool.self) { g in
                            g.contentOffset.y + g.containerSize.height < g.contentSize.height - 1
                        } action: { _, more in moreBelow = more }
                        .overlay(alignment: .bottom) { fade }
                    }
                    BoardRule().padding(.horizontal, 24)
                    Text(sheet.footer).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        .padding(.horizontal, 24).padding(.vertical, 12)
                }
            }
            .frame(maxWidth: 900, maxHeight: 672)
            .padding(24)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("shortcuts")
        }
    }

    /// Three columns once the card is wide enough for them, else two; a short card takes one
    /// scrolling column so no group is ever cut across a column boundary.
    nonisolated static func columnCount(forWidth width: CGFloat, height: CGFloat = .infinity) -> Int {
        if height < Chrome.shortcutsSingleColumnHeight { return 1 }
        return width >= 720 ? 3 : 2
    }

    /// The height a group takes, in rows: its rows, its title and the gap after it.
    nonisolated static func weight(_ group: ShortcutGroupState) -> Int { group.rows.count + 2 }

    /// Groups spread over `count` columns so the tallest column is as short as it can be.
    /// Reading order holds inside each column; ties go to the earliest columns.
    nonisolated static func columns(_ groups: [ShortcutGroupState], count: Int = 2) -> [[ShortcutGroupState]] {
        guard count > 1, groups.count > 1 else { return [groups] + Array(repeating: [], count: max(count - 1, 0)) }
        var best = Array(repeating: 0, count: groups.count)
        var bestTallest = Int.max
        var assignment = Array(repeating: 0, count: groups.count)
        let weights = groups.map(weight)
        func search(_ index: Int, _ heights: [Int]) {
            if index == groups.count {
                let tallest = heights.max() ?? 0
                if tallest < bestTallest { bestTallest = tallest; best = assignment }
                return
            }
            for column in 0..<count {
                // A group never opens a later column before an earlier one has something.
                if column > 0, heights[column - 1] == 0 { break }
                var next = heights
                next[column] += weights[index]
                if (next.max() ?? 0) >= bestTallest { continue }
                assignment[index] = column
                search(index + 1, next)
            }
        }
        search(0, Array(repeating: 0, count: count))
        var columns = [[ShortcutGroupState]](repeating: [], count: count)
        for (group, column) in zip(groups, best) { columns[column].append(group) }
        return columns
    }

    /// A soft fade over the bottom edge while more of the list is below.
    private var fade: some View {
        LinearGradient(
            colors: [Color(hex: p.surface(.l3)).opacity(0), Color(hex: p.surface(.l3))],
            startPoint: .top, endPoint: .bottom
        )
        .frame(height: 28)
        .opacity(moreBelow ? 1 : 0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .animation(.easeOut(duration: 0.15), value: moreBelow)
    }

    private func groupView(_ group: ShortcutGroupState) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardSectionHead(label: group.title)
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(group.rows.enumerated()), id: \.offset) { _, row in
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text(row.keys).ty(Ty.meta.with(size: 13, line: 18, weight: 700))
                            .foregroundStyle(Color(hex: p.text))
                            .frame(width: 96, alignment: .leading)
                        Text(row.action).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
    }
}
