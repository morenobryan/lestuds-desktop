// The words of the "iCloud sync" Settings section, shared by the Mac and the iPhone.
//
// Ruling (M10 ledger, R11): these strings are Swift-owned platform chrome. M9's rule is that
// every word the user reads comes from Rust's ViewState, but sync status describes CloudKit and
// the iCloud account, which only Swift can see (the Rust core has no CloudKit and no account
// state). The copy lives here, in one pure file, so it is reviewable and tested, and the
// screens stay literal-free (the apps' copy guards still scan them). Three lines name the
// device, so they take a `Device`.
import Foundation

public enum ICloudSyncCopy {
    /// The device the words are for.
    public enum Device: Sendable {
        case mac, iPhone

        var noun: String {
            switch self {
            case .mac: "Mac"
            case .iPhone: "iPhone"
            }
        }

        var settingsApp: String {
            switch self {
            case .mac: "System Settings"
            case .iPhone: "Settings"
            }
        }
    }

    public static let title = "iCloud sync"
    public static let toggleLabel = "Sync with iCloud"
    public static let help = "Keeps this library in step with your other devices through your private iCloud."
    public static let syncNow = "Sync now"
    public static let accountLabel = "iCloud account"
    public static let lastSyncedLabel = "Last synced"
    public static let neverSynced = "Never"
    public static let notSetUp = "Not set up in this build"
    public static func notSetUpNote(on device: Device) -> String {
        "This build has no iCloud container, so your library stays on this \(device.noun). Builds signed with an iCloud container can sync."
    }
    public static let off = "Off"
    public static let syncing = "Syncing…"
    public static let upToDate = "Up to date"
    public static let preparing = "Opening the library…"
    public static let storeUnavailable = "Could not open the library for sync."

    /// The one-line status next to the switch.
    public static func status(phase: SyncPhase, pending: Int) -> String {
        switch phase {
        case .off: off
        case .syncing: syncing
        case .error(let message): message
        case .idle:
            switch pending {
            case 0: upToDate
            case 1: "1 change waiting"
            default: "\(pending) changes waiting"
            }
        }
    }

    public static func account(_ status: AccountStatus, on device: Device) -> String {
        switch status {
        case .available: "Signed in"
        case .noAccount: "Not signed in. Sign in to iCloud in \(device.settingsApp)."
        case .restricted: "Restricted on this \(device.noun)"
        case .couldNotDetermine, .temporarilyUnavailable: "Unavailable right now"
        case .unknown: "Checking…"
        }
    }

    /// "Just now", "5 minutes ago", or "Never".
    public static func lastSynced(_ date: Date?, now: Date = Date(), locale: Locale = .current) -> String {
        guard let date else { return neverSynced }
        if now.timeIntervalSince(date) < 45 { return "Just now" }
        let formatter = RelativeDateTimeFormatter()
        formatter.locale = locale
        formatter.unitsStyle = .full
        return formatter.localizedString(for: date, relativeTo: now)
    }

    /// Whether the switch is on: sync is anything but off.
    public static func isOn(_ phase: SyncPhase) -> Bool { phase != .off }

    /// "Sync now" does something only while sync is on and not already running.
    public static func canSyncNow(phase: SyncPhase, ready: Bool) -> Bool {
        guard ready else { return false }
        switch phase {
        case .off, .syncing: return false
        case .idle, .error: return true
        }
    }
}
