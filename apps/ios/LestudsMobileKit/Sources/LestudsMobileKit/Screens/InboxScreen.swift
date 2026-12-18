// Inbox: untriaged items with a File action, batch triage in edit mode, swipe to delete.
import LestudsCommon
import SwiftUI

struct InboxScreen: View {
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @State private var selection = Set<String>()
    @State private var editMode: EditMode = .inactive
    @State private var confirmDelete: ItemRow?

    var body: some View {
        @Bindable var model = model
        NavigationStack(path: $model.inboxPath) {
            List(selection: $selection) {
                SerifTitle("Inbox").selectionDisabled()
                if let inbox = model.inbox {
                    if inbox.items.isEmpty {
                        ContentUnavailableView {
                            Label("Inbox zero", systemImage: "tray")
                        } description: {
                            Text(inbox.emptyMessage ?? "Nothing waiting to be filed.")
                        } actions: {
                            Button("Add a link") { model.presenting = .add(prefill: nil) }.buttonStyle(.bordered)
                        }
                        .listRowBackground(Color.clear)
                        .listRowSeparator(.hidden)
                    }
                    if let line = inbox.countLine, !inbox.items.isEmpty {
                        CapsLabel(line)
                            .listRowBackground(Color.clear)
                            .listRowSeparator(.hidden)
                    }
                    ForEach(inbox.items) { row in
                        // Not a NavigationLink: it adds a disclosure chevron beside the File button,
                        // and the chevron sits outside the separator inset. The row opens the detail
                        // on tap; in edit mode a tap selects the row instead.
                        InboxRow(row: row, editing: editMode.isEditing)
                            .tapToOpen(unless: editMode.isEditing) { model.push(.item(row.id)) }
                        .tag(row.id)
                        .listRowInsets(EdgeInsets())
                        .listRowBackground(Color(hex: p.ground))
                        .listRowSeparatorTint(Color(hex: p.hairlineGround))
                        .swipeActions(edge: .leading, allowsFullSwipe: true) {
                            Button { model.presenting = .triage([row.id]) } label: { Label("File", systemImage: "tray.and.arrow.down") }
                                .tint(Color(hex: p.text))
                        }
                        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                            Button(role: .destructive) { confirmDelete = row } label: { Label("Delete", systemImage: "trash") }
                        }
                        .contextMenu {
                            Button { model.presenting = .triage([row.id]) } label: { Label("File…", systemImage: "tray.and.arrow.down") }
                            if row.hasLink {
                                Button { model.openLink(row.url) } label: { Label("Open original", systemImage: "safari") }
                            }
                            if row.extraction.status == .failed {
                                Button { Task { await model.perform(.retryExtraction(row.id)) } } label: {
                                    Label("Retry extraction", systemImage: "arrow.clockwise")
                                }
                            }
                            Button(role: .destructive) { confirmDelete = row } label: { Label("Delete", systemImage: "trash") }
                        }
                    }
                }
            }
            .listStyle(.plain)
            .lestudsGround()
            .environment(\.editMode, $editMode)
            .serifScreen("Inbox")
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    if !(model.inbox?.items.isEmpty ?? true) { EditButton() }
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button { model.presenting = .add(prefill: nil) } label: { Image(systemName: "plus") }
                        .accessibilityLabel("Add")
                }
            }
            .safeAreaInset(edge: .bottom) {
                if editMode.isEditing && !selection.isEmpty {
                    Button {
                        model.presenting = .triage(Array(selection))
                    } label: {
                        Text(selection.count == 1 ? "File 1 item" : "File \(selection.count) items")
                            .ty(Ty.label.with(size: 16), relativeTo: .headline)
                            .frame(maxWidth: .infinity, minHeight: 28)
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.large)
                    .padding(.horizontal, 20)
                    .padding(.bottom, 8)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
                }
            }
            .animation(.snappy, value: selection.isEmpty)
            .refreshable { await model.refreshAll() }
            .deleteConfirmation($confirmDelete)
            .routes()
        }
        .onChange(of: model.inbox) { _, inbox in
            let live = Set(inbox?.items.map(\.id) ?? [])
            selection.formIntersection(live)
            if live.isEmpty { editMode = .inactive }
        }
        .onChange(of: model.presenting) { _, sheet in
            if sheet == nil, editMode.isEditing, model.inbox.map({ Set($0.items.map(\.id)).isDisjoint(with: selection) }) ?? false {
                selection = []
            }
        }
    }
}

private extension View {
    /// Make the whole row tappable, except where a tap means something else (edit mode).
    @ViewBuilder func tapToOpen(unless disabled: Bool, _ action: @escaping () -> Void) -> some View {
        if disabled {
            self
        } else {
            contentShape(Rectangle())
                .onTapGesture(perform: action)
                .accessibilityAddTraits(.isButton)
        }
    }
}

private struct InboxRow: View {
    let row: ItemRow
    let editing: Bool
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p

    var body: some View {
        BoardRow(
            laneSlot: nil, medium: row.medium, title: row.title,
            meta: [row.extractionLine ?? row.siteLine].compactMap { $0 }.joined(separator: " · "),
            length: row.length, accessory: editing ? nil : AnyView(fileButton))
    }

    private var fileButton: some View {
        Button { model.presenting = .triage([row.id]) } label: {
            Text("File")
                .ty(Ty.meta.with(size: 14, weight: 700), relativeTo: .footnote)
                .foregroundStyle(Color(hex: p.onAccent))
                .padding(.horizontal, 14)
                .frame(minHeight: 32)
                .background(Capsule().fill(Color(hex: p.accent)))
        }
        .buttonStyle(.borderless)
        .accessibilityLabel("File \(row.title)")
    }
}

// MARK: Triage

/// File one or several inbox items into a lane, with an estimate and (for one item) a kind.
struct TriageSheet: View {
    let ids: [String]
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.palette) private var p
    @State private var laneId: String?
    @State private var newLane = ""
    @State private var minutes: Int?
    @State private var medium: Medium?
    @State private var item: ItemDetail?
    @FocusState private var newLaneFocused: Bool

    private var lanes: [LaneInfo] { model.lanes }
    private var canFile: Bool { laneId != nil || !newLane.trimmingCharacters(in: .whitespaces).isEmpty }

    var body: some View {
        NavigationStack {
            Form {
                if ids.count == 1, let item {
                    Section {
                        Text(item.row.title)
                            .ty(Ty.title.with(size: 21), relativeTo: .title3)
                        Text(item.metaLine).ty(Ty.meta, relativeTo: .footnote).foregroundStyle(Color(hex: p.muted))
                    }
                } else if ids.count > 1 {
                    Section { Text("\(ids.count) items") .ty(Ty.title.with(size: 21), relativeTo: .title3) }
                }
                Section {
                    ForEach(lanes) { lane in
                        Button {
                            laneId = lane.id
                            newLane = ""
                            newLaneFocused = false
                        } label: {
                            HStack(spacing: 12) {
                                Circle().fill(Color(hex: p.lane(lane.colourSlot))).frame(width: 12, height: 12)
                                Text(lane.name).foregroundStyle(Color(hex: p.text))
                                if lane.isFocus { Image(systemName: "star.fill").font(.footnote).foregroundStyle(Color(hex: p.star)) }
                                Spacer()
                                if laneId == lane.id { Image(systemName: "checkmark").foregroundStyle(Color(hex: p.text)) }
                            }
                            .contentShape(Rectangle())
                        }
                        .accessibilityAddTraits(laneId == lane.id ? .isSelected : [])
                    }
                    TextField("New lane name", text: $newLane)
                        .focused($newLaneFocused)
                        .textInputAutocapitalization(.words)
                        .onChange(of: newLane) { _, value in if !value.isEmpty { laneId = nil } }
                } header: {
                    Text("Lane")
                }
                Section("Estimate") {
                    EstimateChips(presets: model.inbox?.estimatePresets ?? [], minutes: $minutes)
                }
                if ids.count == 1, let kinds = model.settings?.kinds {
                    Section("Kind") {
                        Picker("Kind", selection: Binding(get: { medium ?? item?.row.medium ?? .article }, set: { medium = $0 })) {
                            ForEach(kinds) { Text($0.label).tag($0.medium) }
                        }
                    }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color(hex: p.ground))
            .navigationTitle(ids.count == 1 ? "File item" : "File \(ids.count) items")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("File") { Task { await file() } }.disabled(!canFile).fontWeight(.semibold)
                }
            }
        }
        .task {
            if ids.count == 1, let detail = try? await model.query(.item(ids[0])).asItem {
                item = detail
                minutes = detail.row.estMinutes
            }
        }
        .presentationDetents([.large])
    }

    private func file() async {
        let target = laneId ?? newLane.trimmingCharacters(in: .whitespaces)
        guard !target.isEmpty else { return }
        if ids.count == 1 {
            if let medium, medium != item?.row.medium { await model.perform(.setMedium(ids[0], medium), announce: false) }
            if await model.perform(.triage(ids[0], lane: target, minutes: minutes)) != nil { dismiss() }
        } else if await model.perform(.triageMany(ids, lane: target, minutes: minutes)) != nil {
            dismiss()
        }
    }
}
