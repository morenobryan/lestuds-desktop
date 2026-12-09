import Foundation
import Observation

/// What Settings shows under iCloud Sync. Task 5 (CloudKit) fills it in; until then the build
/// reports that sync is off.
@MainActor @Observable
public final class SyncStatus {
    public var isAvailable = false
    public var summary = "Off in this build"
    public var detail: String? = "Your library stays on this iPhone until iCloud sync is switched on."
    public var lastSync: Date?
    public var isSyncing = false
    /// Set by the sync layer; Settings shows a Sync now button when it is non-nil.
    public var syncNow: (@MainActor () async -> Void)?

    public init() {}
}
