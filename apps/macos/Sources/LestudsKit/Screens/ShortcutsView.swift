// The keyboard shortcut sheet: a scrim and an overlay card listing every key by screen.
// Every word comes from `ShortcutsState`; the key chips print Rust's key text.
import SwiftUI

struct ShortcutsView: View {
    let store: AppStore
    let sheet: ShortcutsState
    @Environment(\.palette) private var p

    var body: some View {
        ZStack {
            Color(hex: p.scrim).opacity(p.scrimAlpha)
                .contentShape(Rectangle())
                .onTapGesture { store.send(.toggleShortcuts) }
                .accessibilityHidden(true)
            Overlay {
                VStack(alignment: .leading, spacing: 0) {
                    HStack {
                        Text(sheet.title).ty(Ty.section.with(size: 22, line: 28))
                            .foregroundStyle(Color(hex: p.text))
                        Spacer(minLength: 8)
                        IconButton(symbol: "xmark", label: sheet.closeLabel, id: "shortcuts-close") {
                            store.send(.toggleShortcuts)
                        }
                    }
                    .padding(.horizontal, 24).padding(.top, 18).padding(.bottom, 8)
                    ScrollView {
                        HStack(alignment: .top, spacing: 36) {
                            ForEach(Array(Self.columns(sheet.groups).enumerated()), id: \.offset) { _, column in
                                VStack(alignment: .leading, spacing: 22) {
                                    ForEach(column, id: \.title) { group in groupView(group) }
                                }
                                .frame(maxWidth: .infinity, alignment: .topLeading)
                            }
                        }
                        .padding(.horizontal, 24).padding(.vertical, 12)
                    }
                    Text(sheet.footer).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                        .padding(.horizontal, 24).padding(.vertical, 12)
                }
            }
            .frame(maxWidth: 760, maxHeight: 640)
            .padding(24)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("shortcuts")
        }
    }

    /// Two columns of near-equal height: each group goes to the shorter column in turn.
    nonisolated static func columns(_ groups: [ShortcutGroupState]) -> [[ShortcutGroupState]] {
        var columns: [[ShortcutGroupState]] = [[], []]
        var heights = [0, 0]
        for group in groups {
            let shorter = heights[0] <= heights[1] ? 0 : 1
            columns[shorter].append(group)
            heights[shorter] += group.rows.count + 2
        }
        return columns
    }

    private func groupView(_ group: ShortcutGroupState) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Caps(label: group.title.uppercased(), colour: Color(hex: p.muted))
            ForEach(Array(group.rows.enumerated()), id: \.offset) { _, row in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    KeyChip(label: row.keys, kind: .card)
                    Text(row.action).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.text))
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }
}
