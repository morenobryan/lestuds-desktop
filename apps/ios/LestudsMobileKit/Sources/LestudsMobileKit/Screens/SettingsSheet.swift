// Settings: reader text, appearance, iCloud sync status and About.
import LestudsCommon
import SwiftUI

/// The appearance override stored in `AppStorage`.
public enum Appearance: String, CaseIterable, Identifiable, Sendable {
    case system, light, dark
    public var id: String { rawValue }
    public var label: String { rawValue.capitalized }
    public var scheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }
    public static let storageKey = "lestuds.appearance"
}

struct SettingsSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.palette) private var p
    @AppStorage(Appearance.storageKey) private var appearance = Appearance.system

    var body: some View {
        NavigationStack {
            Form {
                if let settings = model.settings { readerSection(settings) }
                Section("Appearance") {
                    Picker("Appearance", selection: $appearance) {
                        ForEach(Appearance.allCases) { Text($0.label).tag($0) }
                    }
                    .pickerStyle(.segmented)
                }
                SyncSection(status: model.sync)
                Section("About") {
                    LabeledContent("Version", value: Self.version)
                    LabeledContent("Library", value: "On this iPhone")
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color(hex: p.ground))
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.fontWeight(.semibold) }
            }
        }
    }

    private func readerSection(_ settings: SettingsData) -> some View {
        Section {
            Picker("Text size", selection: Binding(
                get: { settings.reader.fontSize },
                set: { value in Task { await model.perform(.setReaderSettings(fontSize: value, lineWidth: nil), announce: false); await model.reloadSettings() } })
            ) {
                ForEach(settings.fontOptions) { Text($0.label).tag($0.value) }
            }
            .pickerStyle(.segmented)
            Picker("Line width", selection: Binding(
                get: { settings.reader.lineWidth },
                set: { value in Task { await model.perform(.setReaderSettings(fontSize: nil, lineWidth: value), announce: false); await model.reloadSettings() } })
            ) {
                ForEach(settings.widthOptions) { Text($0.label).tag($0.value) }
            }
            .pickerStyle(.segmented)
            Text("The reader keeps what you borrow from the page: set in Newsreader, one calm column.")
                .font(.reader(points: CGFloat(settings.reader.fontPoints) * 0.9))
                .lineSpacing(3)
                .foregroundStyle(Color(hex: p.secondary))
        } header: {
            Text("Reader")
        } footer: {
            Text("Applies to the next article you open, and the one you are reading.")
        }
    }

    static var version: String {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "0.1.0"
        let build = info?["CFBundleVersion"] as? String ?? "1"
        return "\(version) (\(build))"
    }
}

private struct SyncSection: View {
    let status: SyncStatus
    @Environment(\.palette) private var p

    var body: some View {
        Section {
            LabeledContent("Status") {
                HStack(spacing: 6) {
                    Circle().fill(Color(hex: status.isAvailable ? p.success : p.disabled)).frame(width: 8, height: 8)
                    Text(status.summary)
                }
            }
            if let last = status.lastSync {
                LabeledContent("Last sync") { Text(last, format: .relative(presentation: .named)) }
            }
            if let syncNow = status.syncNow {
                Button("Sync now") { Task { await syncNow() } }.disabled(status.isSyncing)
            }
        } header: {
            Text("iCloud Sync")
        } footer: {
            if let detail = status.detail { Text(detail) }
        }
    }
}
