// The "iCloud sync" panel of Settings: a status line and switch, the account, when it last
// synced, and a Sync now button. It reuses Settings' ruled rows and the quiet chip.
//
// Every word comes from `ICloudSyncCopy` (Swift-owned platform chrome, M10 ruling R11), so this
// file holds no literals. In a build with no CloudKit container it says so and offers nothing.
import LestudsSync
import SwiftUI

struct ICloudSyncSection: View {
    let host: SyncHost
    let model: SyncStatusModel
    @Environment(\.palette) private var p

    private typealias Copy = ICloudSyncCopy

    var body: some View {
        SettingsSection(title: Copy.title) {
            if model.isConfigured { configured } else { unconfigured }
        }
        .accessibilityIdentifier("settings-icloud")
    }

    private var unconfigured: some View {
        Group {
            SettingRow(label: Copy.toggleLabel) {
                text(Copy.notSetUp, weight: 600, colour: p.muted)
            }
            SettingNote(text: Copy.notSetUpNote(on: .mac))
        }
    }

    private var configured: some View {
        let on = Copy.isOn(model.phase)
        return Group {
            SettingRow(label: Copy.toggleLabel, detail: Copy.help) {
                text(
                    host.isReady ? Copy.status(phase: model.phase, pending: model.pendingCount) : Copy.preparing,
                    weight: 600, colour: isError ? p.danger : (on ? p.text : p.muted))
                SettingSwitch(on: on, label: Copy.toggleLabel, id: "toggle-icloud") { host.setEnabled(!on) }
                    .disabled(!host.isReady || host.isToggling)
            }
            if on {
                SettingRow(label: Copy.accountLabel) { text(Copy.account(model.account, on: .mac), colour: p.text) }
                SettingRow(label: Copy.lastSyncedLabel) { text(Copy.lastSynced(model.lastSynced), colour: p.text) }
                HStack {
                    let ready = Copy.canSyncNow(phase: model.phase, ready: host.isReady)
                    QuietChip(label: Copy.syncNow, id: "icloud-sync-now") { host.syncNow() }
                        .disabled(!ready).opacity(ready ? 1 : 0.35)
                    Spacer(minLength: 0)
                }
                .padding(.vertical, 12)
            }
        }
    }

    private var isError: Bool {
        if case .error = model.phase { true } else { false }
    }

    private func text(_ value: String, weight: Int = 400, colour: UInt32) -> some View {
        Text(value).ty(Ty.body.with(size: 14, line: 20, weight: weight)).foregroundStyle(Color(hex: colour))
    }
}
