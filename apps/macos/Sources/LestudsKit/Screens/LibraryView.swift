// The Library: every queued, reading or done item in one ruled table, filtered by status and
// lane. Mirrors crates/lestuds-desktop/src/app/view/library.rs. Every word and every
// show/hide decision comes from `LibraryState`; the row look follows the Bench and Inbox.
import SwiftUI

/// Which columns the table draws at a window width and how wide each is. Kind goes first,
/// then Lane, as on the Bench.
struct LibraryLayout: Equatable {
    var showsLane = true
    var showsKind = true
    var lane: CGFloat = 210
    var kind: CGFloat = 84
    var length: CGFloat = 110
    var status: CGFloat = 150
    var tier = BoardTier.wide

    nonisolated static func forWidth(_ width: CGFloat) -> LibraryLayout {
        let tier = BoardTier.forWidth(width)
        switch tier {
        case .wide: return LibraryLayout(tier: tier)
        case .roomy: return LibraryLayout(lane: 180, length: 100, status: 140, tier: tier)
        case .narrow: return LibraryLayout(showsKind: false, lane: 170, length: 100, status: 140, tier: tier)
        case .tight:
            return LibraryLayout(showsLane: false, showsKind: false, length: 90, status: 130, tier: tier)
        }
    }
}

struct LibraryView: View {
    let store: AppStore
    let state: LibraryState
    @Environment(\.palette) private var p
    @State private var layout = LibraryLayout()

    var body: some View {
        VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    heading
                    filters.padding(.top, 16)
                    board.padding(.top, 20)
                }
                .padding(.horizontal, layout.tier.inset)
                .padding(.top, 20)
                .padding(.bottom, 32)
                .frame(maxWidth: .infinity)
            }
            .overlay(alignment: .bottom) {
                LinearGradient(
                    colors: [Color(hex: p.ground).opacity(0), Color(hex: p.ground)],
                    startPoint: .top, endPoint: .bottom
                )
                .frame(height: 16)
                .allowsHitTesting(false)
            }
            HintLine(
                keys: state.hints,
                more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") { store.send(.toggleShortcuts) },
                pinned: true, inset: layout.tier.inset)
                .background(Color(hex: p.ground))
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { layout = LibraryLayout.forWidth($0) }
        .accessibilityIdentifier("screen-library")
    }

    private var heading: some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(state.heading).ty(Ty.board)
                .foregroundStyle(Color(hex: p.text))
                .accessibilityIdentifier("library-heading")
            if let count = state.countLine {
                Text(count).ty(Ty.body.with(size: 14, line: 20)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.muted))
            }
            Spacer(minLength: 0)
        }
    }

    // MARK: Filters

    private func caption(_ text: String) -> some View {
        Text(text).ty(Ty.meta.with(size: 11, line: 14, weight: 400))
            .foregroundStyle(Color(hex: p.muted))
            .padding(.leading, 2)
    }

    /// The status control, then the lane chips, one quiet line like the Bench's lane line.
    private var filters: some View {
        HStack(alignment: .top, spacing: 20) {
            VStack(alignment: .leading, spacing: 4) {
                caption(state.statusCaption)
                SegTrack(size: .regular) {
                    ForEach(state.statusOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, id: "library-status-\(option.value)") {
                            if let status = LibraryStatus(rawValue: option.value) {
                                store.send(.setLibraryStatus(status))
                            }
                        }
                    }
                }
            }
            .fixedSize()
            VStack(alignment: .leading, spacing: 4) {
                caption(state.laneCaption)
                Wrap(spacing: 4, lineSpacing: 4) {
                    ForEach(state.laneOptions, id: \.value) { lane in
                        Pressable(
                            id: "library-lane-\(lane.value.isEmpty ? "all" : lane.label)",
                            action: { store.send(.setLibraryLane(lane.value.isEmpty ? nil : SectionId(raw: lane.value))) }
                        ) {
                            LaneChipFace(focus: false, chosen: lane.active) {
                                HStack(spacing: 6) {
                                    LaneSwatch(index: lane.colour)
                                    Text(lane.label)
                                }
                            }
                        }
                        .accessibilityAddTraits(lane.active ? .isSelected : [])
                    }
                }
            }
        }
    }

    // MARK: Board

    private var board: some View {
        LazyVStack(spacing: 0) {
            BoardRule()
            columnHeads
            BoardRule()
            if state.rows.isEmpty, let message = state.emptyMessage {
                Text(message).ty(Ty.body).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16).padding(.vertical, 24)
                BoardRule()
            }
            ForEach(state.rows, id: \.id) { row in
                VStack(spacing: 0) {
                    LibraryRow(store: store, state: state, row: row, layout: layout)
                    BoardRule()
                }
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var columnHeads: some View {
        HStack(spacing: 0) {
            BoardHead(label: state.columns.title)
            if layout.showsLane { BoardHead(label: state.columns.lane, width: layout.lane) }
            if layout.showsKind { BoardHead(label: state.columns.kind, width: layout.kind) }
            BoardHead(label: state.columns.length, width: layout.length)
            BoardHead(label: state.columns.status, width: layout.status)
        }
        .frame(height: 36)
    }
}

private struct LibraryRow: View {
    let store: AppStore
    let state: LibraryState
    let row: LibraryRowState
    let layout: LibraryLayout
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        let secondary = Color(hex: row.done ? p.muted : p.secondary)
        HStack(spacing: 0) {
            titleCell
            if layout.showsLane {
                HStack(spacing: 6) {
                    LaneSwatch(index: row.laneColour)
                    Text(row.lane).ty(Ty.body.with(size: 14, line: 20, weight: 400)).lineLimit(1)
                }
                .foregroundStyle(secondary)
                .padding(.horizontal, 16)
                .frame(width: layout.lane, alignment: .leading)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .contextMenu { laneMenu }
            }
            if layout.showsKind {
                KindCellIcon(medium: row.medium, label: row.kind)
                    .foregroundStyle(secondary)
                    .padding(.horizontal, 16)
                    .frame(width: layout.kind, alignment: .leading)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                    .contextMenu { kindMenu }
            }
            Text(row.length).ty(Ty.body.with(size: 14, line: 20, weight: 400)).monospacedDigit()
                .foregroundStyle(secondary).lineLimit(1)
                .padding(.horizontal, 16)
                .frame(width: layout.length, alignment: .leading)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .contextMenu {
                    EstimateMenuItems(store: store, menu: state.estimates, id: row.id, current: row.estMinutes)
                }
            Text(row.statusLabel).ty(Ty.body.with(size: 14, line: 20, weight: 400))
                .foregroundStyle(secondary).lineLimit(1)
                .padding(.horizontal, 16)
                .frame(width: layout.status, alignment: .leading)
        }
        .frame(minHeight: 64)
        .modifier(BoardSelectionBackground(selected: row.selected, hover: hover))
        .contentShape(Rectangle())
        .onHover { hover = $0 }
        .simultaneousGesture(TapGesture(count: 2).onEnded { store.send(.openLibraryItem(row.id)) })
        .simultaneousGesture(TapGesture().onEnded { store.send(.selectLibrary(row.id)) })
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("library-row-\(row.id.raw)")
    }

    private var titleCell: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.title.noHyphenBreak).ty(Ty.body.with(size: 16, line: 22, weight: 500))
                .foregroundStyle(Color(hex: row.done ? p.muted : p.text))
                .lineLimit(2).truncationMode(.tail)
            if let sub = row.sub {
                Text(sub).ty(Ty.meta.with(size: 12, line: 16, weight: 400))
                    .foregroundStyle(Color(hex: p.muted))
                    .lineLimit(1).truncationMode(.tail)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// Right-click on a Lane cell: every lane, the item's own checked. The first option is the
    /// "all lanes" filter, which is not a lane to move to.
    @ViewBuilder private var laneMenu: some View {
        ForEach(state.laneOptions.filter { !$0.value.isEmpty }, id: \.value) { lane in
            Button {
                store.send(.setItemLane(id: row.id, section: SectionId(raw: lane.value)))
            } label: {
                if lane.value == row.section?.raw {
                    Label(lane.label, systemImage: "checkmark")
                } else {
                    Text(lane.label)
                }
            }
        }
    }

    @ViewBuilder private var kindMenu: some View {
        ForEach(state.kinds, id: \.medium) { kind in
            Button {
                store.send(.setItemMedium(id: row.id, medium: kind.medium))
            } label: {
                if kind.medium == row.medium {
                    Label(kind.label, systemImage: "checkmark")
                } else {
                    Text(kind.label)
                }
            }
        }
    }
}
