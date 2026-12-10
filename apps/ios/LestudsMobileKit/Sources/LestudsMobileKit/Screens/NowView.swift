// Now, the bench: the moment as a serif sentence, the chips that set it, and up to five ranked
// rows as native list rows in a departure-board style.
import LestudsCommon
import SwiftUI

struct NowView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p

    var body: some View {
        @Bindable var model = model
        NavigationStack(path: $model.nowPath) {
            Group {
                if let bench = model.bench {
                    BenchList(bench: bench)
                } else {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .lestudsGround()
            .navigationTitle("Now")
            .toolbarTitleDisplayMode(.inline)
            .toolbar { AppToolbar() }
            .routes()
        }
    }
}

/// The toolbar the top-level tabs share: Add and Settings.
struct AppToolbar: ToolbarContent {
    @Environment(AppModel.self) private var model

    var body: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            Button { model.presenting = .settings } label: { Image(systemName: "gearshape") }
                .accessibilityLabel("Settings")
        }
        ToolbarItem(placement: .topBarTrailing) {
            Button { model.presenting = .add(prefill: nil) } label: { Image(systemName: "plus") }
                .accessibilityLabel("Add")
        }
    }
}

private struct BenchList: View {
    let bench: BenchData
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @State private var confirmDelete: BenchRow?

    var body: some View {
        List {
            Section {
                MomentHeader(bench: bench)
                    .listRowInsets(EdgeInsets(top: 4, leading: 20, bottom: 12, trailing: 20))
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
            }
            if bench.rows.isEmpty && bench.later.isEmpty {
                Section {
                    ContentUnavailableView {
                        Label("Nothing to read", systemImage: "tray")
                    } description: {
                        Text(bench.emptyMessage ?? "Nothing fits right now.")
                    } actions: {
                        footerButton
                    }
                    .listRowBackground(Color.clear)
                    .listRowSeparator(.hidden)
                }
            } else {
                Section {
                    if bench.rows.isEmpty, let message = bench.emptyMessage {
                        Text(message)
                            .ty(Ty.body.with(size: 15), relativeTo: .subheadline)
                            .foregroundStyle(Color(hex: p.muted))
                            .listRowBackground(Color.clear)
                    }
                    ForEach(bench.rows) { row in
                        BenchRowView(row: row, confirmDelete: $confirmDelete)
                    }
                }
                if !bench.later.isEmpty {
                    Section {
                        ForEach(bench.later) { row in
                            BenchRowView(row: row, confirmDelete: $confirmDelete)
                        }
                    } header: {
                        CapsLabel(bench.laterLabel).padding(.top, 8)
                    }
                }
                if !bench.footer.isEmpty || bench.footerAction != nil {
                    Section {
                        VStack(alignment: .leading, spacing: 6) {
                            if !bench.footer.isEmpty {
                                Text(bench.footer)
                                    .ty(Ty.meta, relativeTo: .footnote)
                                    .foregroundStyle(Color(hex: p.muted))
                            }
                            footerButton
                        }
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                    }
                }
            }
        }
        .listStyle(.plain)
        .listRowSeparatorTint(Color(hex: p.hairlineGround))
        .refreshable { await model.refreshAll() }
        .confirmationDialog(
            "Delete this item?", isPresented: Binding(get: { confirmDelete != nil }, set: { if !$0 { confirmDelete = nil } }),
            titleVisibility: .visible, presenting: confirmDelete
        ) { row in
            Button("Delete", role: .destructive) { Task { await model.perform(.delete(row.id)) } }
        } message: { row in
            Text(row.title)
        }
    }

    @ViewBuilder private var footerButton: some View {
        if let action = bench.footerAction {
            Button(action.label) { Task { await model.setPlace(action.place) } }
                .ty(Ty.meta.with(size: 14, weight: 600), relativeTo: .footnote)
                .buttonStyle(.bordered)
                .controlSize(.small)
                .tint(Color(hex: p.text))
        }
    }
}

// MARK: Moment

/// The sentence and the three controls that set the moment.
private struct MomentHeader: View {
    let bench: BenchData
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            sentence
            minutesChips
            Picker("Place", selection: Binding(get: { model.place }, set: { value in Task { await model.setPlace(value) } })) {
                ForEach(bench.placeOptions, id: \.place) { Text($0.label).tag($0.place) }
            }
            .pickerStyle(.segmented)
            if !bench.lanes.isEmpty { laneChips }
        }
        .padding(.top, 4)
    }

    private var sentence: some View {
        Text(sentenceText)
            .tracking(-0.5)
            .foregroundStyle(Color(hex: p.text))
            .accessibilityAddTraits(.isHeader)
            .accessibilityLabel(bench.sentence)
    }

    /// The lead in semibold roman and the place word in italic.
    private var sentenceText: AttributedString {
        var lead = AttributedString(bench.sentenceLead)
        lead.font = .custom("NewsreaderRoman-SemiBold", size: 34, relativeTo: .largeTitle)
        var place = AttributedString(bench.sentencePlace)
        place.font = .custom("NewsreaderItalic-MediumItalic", size: 34, relativeTo: .largeTitle)
        return lead + place
    }

    /// One row of equal chips when they fit, else chips that wrap (large and accessibility text
    /// sizes would otherwise cut the labels short).
    private var minutesChips: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { minutesButtons(fills: true) }
            FlowLayout(spacing: 8) { minutesButtons(fills: false) }
        }
    }

    @ViewBuilder private func minutesButtons(fills: Bool) -> some View {
        ForEach(bench.minutesOptions, id: \.label) { option in
            Button { Task { await model.setMinutes(option.minutes) } } label: {
                ChipLabel(title: option.label, chosen: option.active, fills: fills)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(option.minutes.map { "\($0) minutes" } ?? "60 minutes or more")
            .accessibilityAddTraits(option.active ? .isSelected : [])
        }
    }

    private var laneChips: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                Button { Task { await model.setLaneFilter(nil) } } label: {
                    ChipLabel(title: "All lanes", chosen: model.laneFilter == nil)
                }
                .buttonStyle(.plain)
                ForEach(bench.lanes) { lane in
                    Button { Task { await model.setLaneFilter(lane.chosen ? nil : lane.id) } } label: {
                        ChipLabel(title: lane.isFocus ? "★ \(lane.name)" : lane.name, chosen: lane.chosen, laneSlot: lane.colourSlot)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(lane.name), \(lane.count) items")
                }
            }
            .padding(.vertical, 1)
        }
        .scrollClipDisabled()
    }
}

// MARK: Rows

private struct BenchRowView: View {
    let row: BenchRow
    @Binding var confirmDelete: BenchRow?
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p

    var body: some View {
        Button { model.open(row) } label: {
            BoardRow(
                laneSlot: row.laneColour, medium: row.medium, title: row.title,
                meta: meta, length: row.length, status: (row.status, row.statusLabel),
                progress: row.progress, progressLabel: row.progressLabel, boarding: row.boarding)
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets())
        .listRowBackground(Color(hex: row.boarding ? p.boarding : p.ground))
        .swipeActions(edge: .leading, allowsFullSwipe: true) {
            Button { Task { await model.complete(row.id) } } label: { Label("Done", systemImage: "checkmark") }
                .tint(Color(hex: p.success))
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            Button { model.snoozeTarget = row.id } label: { Label("Snooze", systemImage: "moon.zzz") }
                .tint(Color(hex: Palette.light.star))
        }
        .contextMenu {
            Button { model.open(row) } label: {
                Label(row.canRead ? "Read" : "Open", systemImage: row.canRead ? "book" : "arrow.up.forward.square")
            }
            RowMenu(id: row.id, title: row.title, laneId: row.laneId, url: row.url, delete: { confirmDelete = row })
        }
    }

    private var meta: String {
        [row.lane, row.fit ?? row.sub].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

/// The snooze presets as a menu (the trailing swipe and the detail screen use it).
struct SnoozeMenu<Label: View>: View {
    let id: String
    @ViewBuilder let label: Label
    @Environment(AppModel.self) private var model

    var body: some View {
        Menu {
            ForEach(model.settings?.snoozeOptions ?? []) { option in
                Button(option.label) { Task { await model.snooze(id, preset: option.preset) } }
            }
        } label: { label }
    }
}

/// Open, Open original, Details, Move to lane and Delete: the context menu of any item row.
struct RowMenu: View {
    let id: String
    let title: String
    let laneId: String?
    let url: String?
    let delete: () -> Void
    @Environment(AppModel.self) private var model

    var body: some View {
        Button { model.push(.item(id)) } label: { Label("Details", systemImage: "info.circle") }
        if url != nil {
            Button { model.openLink(url) } label: { Label("Open original", systemImage: "safari") }
        }
        Menu {
            ForEach(model.lanes) { lane in
                Button {
                    Task { await model.perform(.moveToLane(id, lane: lane.id)) }
                } label: {
                    if lane.id == laneId { Label(lane.name, systemImage: "checkmark") } else { Text(lane.name) }
                }
            }
        } label: { Label("Move to lane", systemImage: "arrow.right.square") }
        Button { Task { await model.complete(id) } } label: { Label("Mark done", systemImage: "checkmark.circle") }
        Button(role: .destructive, action: delete) { Label("Delete", systemImage: "trash") }
    }
}

// MARK: Routes

extension View {
    /// The destinations every tab's stack can push.
    func routes() -> some View {
        navigationDestination(for: Route.self) { route in
            switch route {
            case .item(let id): DetailScreen(id: id)
            case .reader(let id): ReaderScreen(id: id)
            case .lane(let id): LaneDetailScreen(id: id)
            }
        }
    }
}
