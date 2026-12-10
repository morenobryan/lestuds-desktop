// Lanes: every lane with its colour, focus star and count; a lane's items in order with drag to
// reorder; lane management (new, rename, colour, focus, order, remove).
import LestudsCommon
import SwiftUI

struct LanesView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @State private var ordered: [LaneInfo] = []
    @State private var reordering = false
    @State private var removing: LaneInfo?

    var body: some View {
        @Bindable var model = model
        NavigationStack(path: $model.lanesPath) {
            List {
                SerifTitle("Lanes")
                if ordered.isEmpty {
                    ContentUnavailableView {
                        Label("No lanes yet", systemImage: "rectangle.split.3x1")
                    } description: {
                        Text("A lane is a list you read in order, such as Rust or Essays.")
                    } actions: {
                        Button("New lane") { model.presenting = .newLane }.buttonStyle(.borderedProminent)
                    }
                    .listRowBackground(Color.clear)
                } else {
                    ForEach(ordered) { lane in
                        Button { model.push(.lane(lane.id)) } label: { LaneRow(lane: lane) }
                            .buttonStyle(.plain)
                            .listRowBackground(Color(hex: p.ground))
                            .listRowSeparatorTint(Color(hex: p.hairlineGround))
                            .swipeActions(edge: .leading) {
                                Button { Task { await model.perform(.setFocus(lane.isFocus ? nil : lane.id)) } } label: {
                                    Label(lane.isFocus ? "Unfocus" : "Focus", systemImage: lane.isFocus ? "star.slash" : "star")
                                }
                                .tint(Color(hex: Palette.light.star))
                            }
                            .swipeActions(edge: .trailing) {
                                Button(role: .destructive) { removing = lane } label: { Label("Remove", systemImage: "trash") }
                                Button { model.presenting = .laneSettings(lane.id) } label: { Label("Edit", systemImage: "slider.horizontal.3") }
                                    .tint(.gray)
                            }
                            .contextMenu { laneMenu(lane) }
                    }
                    .onMove(perform: moveLanes)
                }
            }
            .listStyle(.plain)
            .lestudsGround()
            .serifScreen("Lanes")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) { EditButton() }
                ToolbarItem(placement: .topBarTrailing) {
                    Button { model.presenting = .newLane } label: { Image(systemName: "plus") }
                        .accessibilityLabel("New lane")
                }
            }
            .refreshable { await model.refreshAll() }
            .routes()
        }
        .onAppear { ordered = model.lanes }
        .onChange(of: model.lanes) { _, new in if !reordering { ordered = new } }
        .confirmationDialog(
            "Remove this lane?", isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            titleVisibility: .visible, presenting: removing
        ) { lane in
            Button("Remove \(lane.name)", role: .destructive) { Task { await model.perform(.removeLane(lane.id)) } }
        } message: { lane in
            Text("Its items go back to the inbox.")
        }
    }

    @ViewBuilder private func laneMenu(_ lane: LaneInfo) -> some View {
        Button { model.presenting = .laneSettings(lane.id) } label: { Label("Lane settings", systemImage: "slider.horizontal.3") }
        Button { Task { await model.perform(.setFocus(lane.isFocus ? nil : lane.id)) } } label: {
            Label(lane.isFocus ? "Remove focus" : "Make focus lane", systemImage: "star")
        }
        Button { Task { await model.perform(.moveLane(lane.id, up: true)) } } label: { Label("Move up", systemImage: "arrow.up") }
            .disabled(lane.position == 0)
        Button { Task { await model.perform(.moveLane(lane.id, up: false)) } } label: { Label("Move down", systemImage: "arrow.down") }
            .disabled(lane.position == ordered.count - 1)
        Button(role: .destructive) { removing = lane } label: { Label("Remove lane", systemImage: "trash") }
    }

    private func moveLanes(from source: IndexSet, to destination: Int) {
        guard let from = source.first else { return }
        let target = destination > from ? destination - 1 : destination
        guard target != from else { return }
        let id = ordered[from].id
        ordered.move(fromOffsets: source, toOffset: destination)
        reordering = true
        Task {
            // One request per step, with no refresh in between: a refresh would put the list in
            // an intermediate order and make the row jump. One refresh at the end shows the truth.
            for _ in 0..<abs(target - from) {
                if await model.perform(.moveLane(id, up: target < from), announce: false, refresh: false) == nil { break }
            }
            reordering = false
            model.changed()
            model.reorderTickBump()
        }
    }
}

private struct LaneRow: View {
    let lane: LaneInfo
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 14) {
            Circle().fill(Color(hex: p.lane(lane.colourSlot))).frame(width: 14, height: 14).accessibilityHidden(true)
            Text(lane.name)
                .ty(Ty.title.with(size: 21), relativeTo: .title3)
                .foregroundStyle(Color(hex: p.text))
                .lineLimit(2)
            if lane.isFocus {
                Image(systemName: "star.fill")
                    .font(.footnote)
                    .foregroundStyle(Color(hex: p.star))
                    .accessibilityLabel("Focus lane")
            }
            Spacer(minLength: 8)
            Text(lane.countLabel)
                .ty(Ty.meta, relativeTo: .footnote)
                .foregroundStyle(Color(hex: p.muted))
            Image(systemName: "chevron.right")
                .font(.footnote.weight(.semibold))
                .foregroundStyle(Color(hex: p.muted).opacity(0.6))
                .accessibilityHidden(true)
        }
        .padding(.vertical, 10)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
    }
}

// MARK: Lane detail

struct LaneDetailScreen: View {
    let id: String
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @Environment(\.editMode) private var editMode
    @State private var data: LaneItemsData?
    @State private var items: [ItemRow] = []
    @State private var confirmDelete: ItemRow?

    var body: some View {
        List {
            SerifTitle(data?.lane.name ?? "", laneSlot: data?.lane.colourSlot)
            if let data, items.isEmpty {
                ContentUnavailableView {
                    Label("Nothing in \(data.lane.name)", systemImage: "tray")
                } description: {
                    Text("File items here from the inbox, or move them from another lane.")
                }
                .listRowBackground(Color.clear)
            }
            ForEach(items) { row in
                Button { model.open(row) } label: { ItemListRow(row: row) }
                    .buttonStyle(.plain)
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color(hex: p.ground))
                    .listRowSeparatorTint(Color(hex: p.hairlineGround))
                    .moveDisabled(row.state != .queued)
                    .itemSwipeActions(row, confirmDelete: $confirmDelete)
                    .contextMenu {
                        RowMenu(id: row.id, title: row.title, laneId: row.laneId, url: row.url, delete: { confirmDelete = row })
                    }
            }
            .onMove(perform: move)
        }
        .listStyle(.plain)
        .lestudsGround()
        .serifScreen(data?.lane.name ?? "Lane")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) { EditButton() }
            ToolbarItem(placement: .topBarTrailing) {
                Button { model.presenting = .laneSettings(id) } label: { Image(systemName: "slider.horizontal.3") }
                    .accessibilityLabel("Lane settings")
            }
        }
        .task(id: model.revision) { await load() }
        .refreshable { await load() }
        .deleteConfirmation($confirmDelete)
        .sensoryFeedback(.impact(weight: .light), trigger: model.reorderTick)
    }

    private func load() async {
        if let value = try? await model.query(.laneItems(id)).asLaneItems {
            data = value
            items = value.items
        }
    }

    private func move(from source: IndexSet, to destination: Int) {
        guard let from = source.first, items[from].state == .queued else { return }
        let moved = items[from]
        items.move(fromOffsets: source, toOffset: destination)
        guard let index = items.firstIndex(where: { $0.id == moved.id }) else { return }
        let request: Request
        if index + 1 < items.count, items[index + 1].state == .queued {
            request = .moveItem(moved.id, before: items[index + 1].id)
        } else if index > 0, items[index - 1].state == .queued {
            request = .moveItem(moved.id, after: items[index - 1].id)
        } else {
            return
        }
        Task {
            if let done = await model.perform(request, announce: false) {
                model.reorderTickBump()
                if done.outcome == "estimateGroupBoundary" {
                    model.showToast("Items reorder within their time estimate group.", undoToken: nil)
                }
            }
            await load()
        }
    }
}

// MARK: Item rows for lanes, inbox and search

struct ItemListRow: View {
    let row: ItemRow
    var showsState = true

    var body: some View {
        BoardRow(
            laneSlot: row.laneColour, medium: row.medium, title: row.title,
            meta: meta, length: row.length,
            progress: row.progress, progressLabel: row.progressLabel)
    }

    private var meta: String {
        var parts: [String] = []
        if showsState, row.state != .queued { parts.append(row.stateLabel) }
        if let line = row.extractionLine { parts.append(line) } else if let site = row.siteLine { parts.append(site) }
        if let hint = row.positionHint { parts.append(hint) }
        return parts.joined(separator: " · ")
    }
}

extension View {
    /// Done on the leading edge, Snooze and Delete on the trailing edge.
    func itemSwipeActions(_ row: ItemRow, confirmDelete: Binding<ItemRow?>) -> some View {
        modifier(ItemSwipeActions(row: row, confirmDelete: confirmDelete))
    }

    func deleteConfirmation(_ row: Binding<ItemRow?>) -> some View {
        modifier(DeleteConfirmation(row: row))
    }
}

private struct ItemSwipeActions: ViewModifier {
    let row: ItemRow
    @Binding var confirmDelete: ItemRow?
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p

    func body(content: Content) -> some View {
        content
            .swipeActions(edge: .leading, allowsFullSwipe: true) {
                if row.state == .queued || row.state == .reading {
                    Button { Task { await model.complete(row.id) } } label: { Label("Done", systemImage: "checkmark") }
                        .tint(Color(hex: p.success))
                }
            }
            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                Button(role: .destructive) { confirmDelete = row } label: { Label("Delete", systemImage: "trash") }
                if row.state == .queued || row.state == .reading {
                    Button { model.snoozeTarget = row.id } label: { Label("Snooze", systemImage: "moon.zzz") }
                        .tint(Color(hex: Palette.light.star))
                }
            }
    }
}

private struct DeleteConfirmation: ViewModifier {
    @Binding var row: ItemRow?
    @Environment(AppModel.self) private var model

    func body(content: Content) -> some View {
        content.confirmationDialog(
            "Delete this item?", isPresented: Binding(get: { row != nil }, set: { if !$0 { row = nil } }),
            titleVisibility: .visible, presenting: row
        ) { row in
            Button("Delete", role: .destructive) { Task { await model.perform(.delete(row.id)) } }
        } message: { row in
            Text(row.title)
        }
    }
}
