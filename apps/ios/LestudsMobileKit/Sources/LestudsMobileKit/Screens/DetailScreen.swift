// Item detail: a grouped form with the title, metadata, the fields the item's actions allow
// you to edit, and the actions themselves.
import LestudsCommon
import SwiftUI

struct DetailScreen: View {
    let id: String
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @State private var item: ItemDetail?
    @State private var failure: String?
    @State private var notes = ""
    @State private var hint = ""
    @State private var page = ""
    @State private var totalPages = ""
    @State private var percent = 0.0
    @State private var customEstimate = false
    @State private var customText = ""
    @State private var confirmDelete = false
    @FocusState private var focus: Field?

    private enum Field: Hashable { case notes, hint, page, total }

    var body: some View {
        Group {
            if let item {
                form(item)
            } else if let failure {
                ContentUnavailableView("Item not found", systemImage: "questionmark.folder", description: Text(failure))
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Color(hex: p.ground))
        .navigationTitle("Details")
        .navigationBarTitleDisplayMode(.inline)
        .task(id: model.revision) { await load() }
    }

    private func load() async {
        switch await model.query(.item(id)) {
        case .item(let value):
            item = value
            failure = nil
            if focus != .notes { notes = value.notes ?? "" }
            if focus != .hint { hint = value.row.positionHint ?? "" }
            if focus != .page, focus != .total {
                page = value.page.map(String.init) ?? ""
                totalPages = value.totalPages.map(String.init) ?? ""
            }
            percent = value.row.progress * 100
        case .error(let message):
            failure = message
        default:
            break
        }
    }

    private func form(_ item: ItemDetail) -> some View {
        let actions = item.actions
        return Form {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Text(item.row.title)
                        .font(.custom("NewsreaderRoman-SemiBold", size: 26, relativeTo: .title))
                        .foregroundStyle(Color(hex: p.text))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityAddTraits(.isHeader)
                    Text(item.metaLine).ty(Ty.meta, relativeTo: .footnote).foregroundStyle(Color(hex: p.muted))
                    if let lane = item.row.lane {
                        HStack(spacing: 8) {
                            LaneDot(slot: item.row.laneColour)
                            Text(lane).ty(Ty.label, relativeTo: .subheadline)
                        }
                    }
                    if let line = item.row.extractionLine {
                        Text(line).ty(Ty.meta, relativeTo: .footnote).foregroundStyle(Color(hex: p.muted))
                    }
                }
                .padding(.vertical, 4)
            }

            if actions.openReader || actions.openOriginal {
                Section {
                    if actions.openReader {
                        Button { model.push(.reader(id)) } label: { Label("Read", systemImage: "book") }
                            .fontWeight(.semibold)
                    }
                    if actions.openOriginal {
                        Button { model.openLink(item.row.url) } label: { Label("Open original", systemImage: "safari") }
                    }
                }
            }

            Section("Details") {
                ForEach(Array(item.metadata.enumerated()), id: \.offset) { _, line in
                    LabeledContent(line.label) {
                        HStack(spacing: 6) {
                            LaneDot(slot: line.colour)
                            Text(line.value)
                        }
                    }
                }
                if let byline = item.byline { LabeledContent("Byline", value: byline) }
                if let site = item.site { LabeledContent("Site", value: site) }
                if let caption = item.progressCaption { LabeledContent("Progress", value: caption) }
            }

            Section("Edit") {
                LabeledContent("Estimate") { estimateMenu(item) }
                if actions.moveToLane || actions.triage {
                    LabeledContent("Lane") { laneMenu(item) }
                }
                Picker("Kind", selection: Binding(get: { item.row.medium }, set: { value in
                    Task { await model.perform(.setMedium(id, value), announce: false) }
                })) {
                    ForEach(model.settings?.kinds ?? []) { Text($0.label).tag($0.medium) }
                }
                if actions.editPosition {
                    TextField("Where you stopped", text: $hint)
                        .focused($focus, equals: .hint)
                        .onSubmit { commitHint() }
                        .onChange(of: focus) { old, _ in if old == .hint { commitHint() } }
                }
                if actions.editPages {
                    HStack {
                        Text("Page")
                        TextField("0", text: $page).keyboardType(.numberPad).multilineTextAlignment(.trailing)
                            .focused($focus, equals: .page)
                        Text("of")
                        TextField("0", text: $totalPages).keyboardType(.numberPad).multilineTextAlignment(.trailing)
                            .focused($focus, equals: .total)
                    }
                    .onChange(of: focus) { old, _ in if old == .page || old == .total { commitPages() } }
                }
                if actions.editCourseProgress {
                    VStack(alignment: .leading) {
                        HStack {
                            Text("Course progress")
                            Spacer()
                            Text("\(Int(percent))%").monospacedDigit().foregroundStyle(Color(hex: p.muted))
                        }
                        Slider(value: $percent, in: 0...100, step: 5) { editing in
                            if !editing { Task { await model.perform(.setCourseProgress(id, percent: Int(percent)), announce: false) } }
                        }
                    }
                }
                if actions.editNotes {
                    TextField("Notes", text: $notes, axis: .vertical)
                        .lineLimit(3...10)
                        .focused($focus, equals: .notes)
                        .onChange(of: focus) { old, _ in if old == .notes { commitNotes() } }
                }
            }

            Section("Actions") {
                if actions.complete {
                    Button { Task { if await model.complete(id) { model.pop() } } } label: { Label("Mark done", systemImage: "checkmark.circle") }
                }
                if actions.markConsumed {
                    Button { Task { await model.perform(.markConsumed(id)) } } label: {
                        Label(actions.markConsumedLabel, systemImage: "checkmark.seal")
                    }
                }
                if actions.snooze {
                    SnoozeMenu(id: id) { Label("Snooze", systemImage: "moon.zzz") }
                }
                if actions.triage {
                    Button { model.presenting = .triage([id]) } label: { Label("File into a lane", systemImage: "tray.and.arrow.down") }
                }
                if actions.backToInbox {
                    Button { Task { await model.perform(.backToInbox(id)) } } label: { Label("Back to inbox", systemImage: "tray.and.arrow.up") }
                }
                if actions.retryExtraction {
                    Button { Task { await model.perform(.retryExtraction(id)) } } label: { Label("Retry extraction", systemImage: "arrow.clockwise") }
                }
                Button(role: .destructive) { confirmDelete = true } label: { Label("Delete", systemImage: "trash") }
            }
        }
        .scrollContentBackground(.hidden)
        .scrollDismissesKeyboard(.interactively)
        .confirmationDialog("Delete this item?", isPresented: $confirmDelete, titleVisibility: .visible) {
            Button("Delete", role: .destructive) { Task { if await model.perform(.delete(id)) != nil { model.pop() } } }
        } message: { Text(item.row.title) }
        .alert("Custom estimate", isPresented: $customEstimate) {
            TextField("Minutes or 1h30", text: $customText)
            Button("Set") { Task { await model.perform(.setEstimate(id, text: customText), announce: false) } }
            Button("Cancel", role: .cancel) {}
        }
    }

    // MARK: Menus and commits

    private func estimateMenu(_ item: ItemDetail) -> some View {
        Menu {
            ForEach(model.settings?.estimatePresets ?? []) { preset in
                Button(preset.label) { Task { await model.perform(.setEstimate(id, minutes: preset.minutes), announce: false) } }
            }
            Button("Custom…") { customText = ""; customEstimate = true }
            if item.row.estMinutes != nil {
                Button("Clear estimate", role: .destructive) { Task { await model.perform(.setEstimate(id, minutes: nil), announce: false) } }
            }
        } label: {
            Text(item.row.length).foregroundStyle(Color(hex: p.text))
        }
    }

    private func laneMenu(_ item: ItemDetail) -> some View {
        Menu {
            ForEach(model.lanes) { lane in
                Button {
                    Task {
                        if item.actions.moveToLane {
                            await model.perform(.moveToLane(id, lane: lane.id), announce: false)
                        } else {
                            await model.perform(.triage(id, lane: lane.id, minutes: item.row.estMinutes))
                        }
                    }
                } label: {
                    if lane.id == item.row.laneId { Label(lane.name, systemImage: "checkmark") } else { Text(lane.name) }
                }
            }
        } label: {
            HStack(spacing: 6) {
                LaneDot(slot: item.row.laneColour)
                Text(item.row.lane ?? "Choose").foregroundStyle(Color(hex: p.text))
            }
        }
    }

    private func commitNotes() {
        guard notes != (item?.notes ?? "") else { return }
        Task { await model.perform(.setNotes(id, notes), announce: false) }
    }

    private func commitHint() {
        guard hint != (item?.row.positionHint ?? "") else { return }
        Task { await model.perform(.setPositionHint(id, hint), announce: false) }
    }

    private func commitPages() {
        guard let current = Int(page), let total = Int(totalPages), total > 0, current <= total else { return }
        guard current != item?.page || total != item?.totalPages else { return }
        Task { await model.perform(.setPages(id, page: current, totalPages: total), announce: false) }
    }
}
