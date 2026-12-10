// New lane and lane settings: rename, colour, focus, order and remove.
import LestudsCommon
import SwiftUI

struct NewLaneSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.palette) private var p
    @State private var name = ""
    @State private var colour: Int?
    @State private var focus = false
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            Form {
                Section("Name") {
                    TextField("Rust, Essays, Research…", text: $name)
                        .focused($focused)
                        .textInputAutocapitalization(.words)
                        .submitLabel(.done)
                        .onSubmit { Task { await create() } }
                }
                Section("Colour") { LaneColourPicker(selection: $colour) }
                Section { Toggle("Focus lane", isOn: $focus).tint(Color(hex: p.star)) } footer: {
                    Text("The focus lane ranks first on Now.")
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color(hex: p.ground))
            .navigationTitle("New lane")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Create") { Task { await create() } }
                        .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
                        .fontWeight(.semibold)
                }
            }
        }
        .onAppear { focused = true }
        .presentationDetents([.medium, .large])
    }

    private func create() async {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, let done = await model.perform(.createLane(trimmed), announce: false), let id = done.id else { return }
        if let colour { await model.perform(.setLaneColour(id, colour), announce: false) }
        if focus { await model.perform(.setFocus(id), announce: false) }
        dismiss()
    }
}

struct LaneSettingsSheet: View {
    let id: String
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.palette) private var p
    @State private var name = ""
    @State private var loaded = false
    @State private var confirmRemove = false

    private var lane: LaneInfo? { model.lanes.first { $0.id == id } }

    var body: some View {
        NavigationStack {
            Form {
                if let lane {
                    Section("Name") {
                        TextField("Lane name", text: $name)
                            .textInputAutocapitalization(.words)
                            .submitLabel(.done)
                            .onSubmit { Task { await rename(lane) } }
                    }
                    Section("Colour") {
                        LaneColourPicker(selection: Binding(
                            get: { lane.colour },
                            set: { value in Task { await model.perform(.setLaneColour(id, value), announce: false) } }))
                    }
                    Section {
                        Toggle("Focus lane", isOn: Binding(
                            get: { lane.isFocus },
                            set: { on in Task { await model.perform(.setFocus(on ? id : nil), announce: false) } }))
                            .tint(Color(hex: p.star))
                    } footer: {
                        Text("The focus lane ranks first on Now.")
                    }
                    Section("Order") {
                        Button { Task { await model.perform(.moveLane(id, up: true), announce: false) } } label: {
                            Label("Move up", systemImage: "arrow.up")
                        }
                        .disabled(lane.position == 0)
                        Button { Task { await model.perform(.moveLane(id, up: false), announce: false) } } label: {
                            Label("Move down", systemImage: "arrow.down")
                        }
                        .disabled(lane.position >= model.lanes.count - 1)
                    }
                    Section {
                        Button("Remove lane", role: .destructive) { confirmRemove = true }
                    } footer: {
                        Text("Its items go back to the inbox.")
                    }
                } else {
                    ContentUnavailableView("Lane not found", systemImage: "rectangle.split.3x1")
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color(hex: p.ground))
            .navigationTitle("Lane settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { Task { if let lane { await rename(lane) }; dismiss() } }.fontWeight(.semibold)
                }
            }
            .confirmationDialog("Remove this lane?", isPresented: $confirmRemove, titleVisibility: .visible) {
                Button("Remove lane", role: .destructive) {
                    Task {
                        if await model.perform(.removeLane(id)) != nil {
                            dismiss()
                            model.popLane(id)
                        }
                    }
                }
            } message: { Text("Its items go back to the inbox.") }
        }
        .onAppear { if !loaded, let lane { name = lane.name; loaded = true } }
        .presentationDetents([.large])
    }

    private func rename(_ lane: LaneInfo) async {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, trimmed != lane.name else { return }
        await model.perform(.renameLane(id, trimmed), announce: false)
    }
}
