// Settings: reader text, appearance, iCloud sync status and About.
import LestudsCommon
import LestudsSync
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
            ScrollViewReader { proxy in
            Form {
                if let settings = model.settings { readerSection(settings) }
                if let settings = model.settings { widgetSection(settings) }
                Section("Appearance") {
                    Picker("Appearance", selection: $appearance) {
                        ForEach(Appearance.allCases) { Text($0.label).tag($0) }
                    }
                    .pickerStyle(.segmented)
                }
                SyncSection(host: model.sync)
                Section("About") {
                    LabeledContent("Version", value: Self.version)
                    LabeledContent("Library", value: "On this iPhone")
                }
                .id("about")
            }
            #if DEBUG
            .task {
                guard DebugSync.requested else { return }
                try? await Task.sleep(for: .milliseconds(1200))
                proxy.scrollTo("about", anchor: .bottom)
            }
            #endif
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

    private func widgetSection(_ settings: SettingsData) -> some View {
        Section {
            Picker("Widget time", selection: Binding(
                get: { settings.defaultMinutes },
                set: { value in Task { await model.perform(.setDefaultMinutes(value), announce: false); await model.reloadSettings() } })
            ) {
                ForEach(settings.defaultMinutesOptions) { Text($0.label).tag($0.minutes) }
            }
            .accessibilityIdentifier("widget-time")
        } header: {
            Text("Widget")
        } footer: {
            Text("The Home Screen and Lock Screen widget shows what fits this much time on the phone.")
        }
    }

    static var version: String {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "0.1.0"
        let build = info?["CFBundleVersion"] as? String ?? "1"
        return "\(version) (\(build))"
    }
}

/// The iCloud section. Every word comes from `ICloudSyncCopy`, shared with the Mac.
private struct SyncSection: View {
    let host: SyncHost
    @Environment(\.palette) private var p
    private typealias Copy = ICloudSyncCopy

    private var model: SyncStatusModel { host.model }

    var body: some View {
        if model.isConfigured { configured } else { unconfigured }
    }

    private var unconfigured: some View {
        Section {
            LabeledContent(Copy.toggleLabel) { Text(Copy.notSetUp).foregroundStyle(Color(hex: p.muted)) }
        } header: {
            Text(Copy.title)
        } footer: {
            Text(Copy.notSetUpNote(on: .iPhone))
        }
        .accessibilityIdentifier("settings-icloud")
    }

    private var configured: some View {
        let on = Copy.isOn(model.phase)
        return Section {
            Toggle(
                Copy.toggleLabel,
                isOn: Binding(get: { on }, set: { host.setEnabled($0) })
            )
            .tint(Color(hex: p.success))
            .disabled(!host.isReady || host.isToggling)
            .accessibilityIdentifier("toggle-icloud")
            LabeledContent("Status") {
                HStack(spacing: 6) {
                    Circle().fill(Color(hex: dot(on))).frame(width: 8, height: 8)
                    Text(host.isReady ? Copy.status(phase: model.phase, pending: model.pendingCount) : Copy.preparing)
                }
            }
            if on {
                LabeledContent(Copy.accountLabel) { Text(Copy.account(model.account, on: .iPhone)).multilineTextAlignment(.trailing) }
                LabeledContent(Copy.lastSyncedLabel) { Text(Copy.lastSynced(model.lastSynced)) }
                Button(Copy.syncNow) { host.syncNow() }
                    .disabled(!Copy.canSyncNow(phase: model.phase, ready: host.isReady))
                    .accessibilityIdentifier("icloud-sync-now")
            }
        } header: {
            Text(Copy.title)
        } footer: {
            Text(Copy.help)
        }
        .accessibilityIdentifier("settings-icloud")
    }

    private func dot(_ on: Bool) -> UInt32 {
        if case .error = model.phase { return p.danger }
        return on ? p.success : p.disabled
    }
}
