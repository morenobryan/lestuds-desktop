// Add: a link (offered from the clipboard through PasteButton, which never prompts) or a
// manual entry with title, kind, lane, estimate, optional link and notes.
import LestudsCommon
import SwiftUI
import UIKit

struct AddSheet: View {
    let prefill: String?
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.palette) private var p

    private enum Mode: String, CaseIterable { case link = "Link", manual = "Manual" }

    @State private var mode: Mode = .link
    @State private var link = ""
    @State private var title = ""
    @State private var medium: Medium = .article
    @State private var laneId: String?
    @State private var minutes: Int?
    @State private var url = ""
    @State private var notes = ""
    @State private var duplicate: Done?
    @State private var busy = false
    @State private var clipboardHasURL = false
    @FocusState private var linkFocused: Bool

    private var needsLink: Bool { model.settings?.kinds.first { $0.medium == medium }?.needsLink ?? false }

    private var canAdd: Bool {
        switch mode {
        case .link: !link.trimmingCharacters(in: .whitespaces).isEmpty
        case .manual:
            !title.trimmingCharacters(in: .whitespaces).isEmpty && (!needsLink || !url.trimmingCharacters(in: .whitespaces).isEmpty)
        }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Add", selection: $mode) {
                        ForEach(Mode.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets())
                }
                if mode == .link { linkSection } else { manualSections }
                if let duplicate {
                    Section {
                        Label(duplicate.message ?? "Already in your library", systemImage: "info.circle")
                            .foregroundStyle(Color(hex: p.starText))
                        if let id = duplicate.id {
                            Button("Show it") {
                                dismiss()
                                model.push(.item(id))
                            }
                        }
                    }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color(hex: p.ground))
            .navigationTitle("Add")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Add") { Task { await add() } }.disabled(!canAdd || busy).fontWeight(.semibold)
                }
            }
        }
        .task {
            clipboardHasURL = UIPasteboard.general.hasURLs
            #if DEBUG
            if ProcessInfo.processInfo.arguments.contains("manual") { mode = .manual }
            #endif
            if let prefill { link = prefill }
            #if DEBUG
            if ProcessInfo.processInfo.arguments.contains("-LestudsAddSubmit") {
                try? await Task.sleep(for: .milliseconds(600))
                await add()
            }
            #endif
        }
        .presentationDetents([.large])
    }

    private var linkSection: some View {
        Section {
            TextField("https://…", text: $link)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($linkFocused)
                .submitLabel(.done)
                .onSubmit { if canAdd { Task { await add() } } }
            PasteButton(payloadType: URL.self) { urls in
                if let first = urls.first {
                    Task { @MainActor in link = first.absoluteString }
                }
            }
            .labelStyle(.titleAndIcon)
            .buttonBorderShape(.capsule)
            .tint(Color(hex: p.text))
        } header: {
            Text("Link")
        } footer: {
            Text(clipboardHasURL
                ? "Your clipboard has a link. Tap Paste to use it."
                : "The page is saved to your inbox and its text is fetched for the reader.")
        }
    }

    @ViewBuilder private var manualSections: some View {
        Section {
            TextField("Title", text: $title, axis: .vertical)
                .textInputAutocapitalization(.sentences)
            Picker("Kind", selection: $medium) {
                ForEach(model.settings?.kinds ?? []) { Text($0.label).tag($0.medium) }
            }
            Picker("Lane", selection: $laneId) {
                Text("Inbox").tag(String?.none)
                ForEach(model.lanes) { lane in
                    HStack { Text(lane.name) }.tag(String?.some(lane.id))
                }
            }
        }
        Section("Estimate") {
            EstimateChips(presets: model.settings?.estimatePresets ?? [], minutes: $minutes)
        }
        Section {
            TextField(needsLink ? "Link (required)" : "Link (optional)", text: $url)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            TextField("Notes", text: $notes, axis: .vertical).lineLimit(2...6)
        }
    }

    private func add() async {
        busy = true
        defer { busy = false }
        let request: Request
        switch mode {
        case .link:
            request = .captureLink(link.trimmingCharacters(in: .whitespacesAndNewlines))
        case .manual:
            let trimmedURL = url.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedNotes = notes.trimmingCharacters(in: .whitespacesAndNewlines)
            request = .addEntry(
                title: title.trimmingCharacters(in: .whitespacesAndNewlines), medium: medium, lane: laneId,
                minutes: minutes, url: trimmedURL.isEmpty ? nil : trimmedURL, notes: trimmedNotes.isEmpty ? nil : trimmedNotes)
        }
        guard let done = await model.perform(request, announce: false) else { return }
        if done.duplicate == true {
            duplicate = done
        } else {
            dismiss()
            model.showToast(mode == .link || laneId == nil ? "Saved to Inbox" : "Added to your lane", undoToken: nil)
        }
    }
}
