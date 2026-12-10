// The only file that touches CKSyncEngine and CKContainer. It is thin on purpose: it converts
// engine events to `SyncEngineEvent`, answers the engine's batch request from the handler, and
// wraps the engine as a `SyncEngineControl`. Nothing in it can run without iCloud, so nothing
// in it decides anything.
//
// R5: `CKContainer(identifier:)` without the iCloud entitlement crashes the process, so the
// container is created lazily, only after the coordinator has found a configured container id,
// and on the Mac only after the code signature is seen to carry that container.
import CloudKit
import Foundation
import Security

// MARK: Backend

/// What the coordinator needs from CloudKit: an engine, and the account's status.
public protocol SyncBackend: Sendable {
    /// Create the engine. `stateData` is the JSON of a saved `CKSyncEngine.State.Serialization`.
    func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl
    func accountStatus() async -> AccountStatus
}

public enum SyncSetupError: Error, Sendable, Equatable, LocalizedError {
    /// The app's signature does not carry the iCloud container, so CloudKit would crash.
    case notEntitled(String)

    public var errorDescription: String? {
        switch self {
        case .notEntitled: "This build is not signed for iCloud."
        }
    }
}

/// The real backend: the private database of the configured container.
public final class CloudKitBackend: SyncBackend {
    private let containerIdentifier: String
    private let container = Locked<CKContainer?>(nil)

    /// Creating the backend touches nothing; the container is created on first use.
    public init(containerIdentifier: String) {
        self.containerIdentifier = containerIdentifier
    }

    private func resolveContainer() throws -> CKContainer {
        try container.withLock { cached in
            if let cached { return cached }
            guard Entitlements.hasContainer(containerIdentifier) else {
                throw SyncSetupError.notEntitled(containerIdentifier)
            }
            let made = CKContainer(identifier: containerIdentifier)
            cached = made
            return made
        }
    }

    public func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl {
        let container = try resolveContainer()
        let serialization = stateData.flatMap { try? JSONDecoder().decode(CKSyncEngine.State.Serialization.self, from: $0) }
        let delegate = SyncEngineDelegate(handler: handler)
        var configuration = CKSyncEngine.Configuration(
            database: container.privateCloudDatabase, stateSerialization: serialization, delegate: delegate)
        configuration.automaticallySync = true
        return CKEngineControl(engine: CKSyncEngine(configuration), delegate: delegate)
    }

    public func accountStatus() async -> AccountStatus {
        guard let container = try? resolveContainer() else { return .unknown }
        do {
            return AccountStatus(try await container.accountStatus())
        } catch {
            return .couldNotDetermine
        }
    }
}

extension AccountStatus {
    init(_ status: CKAccountStatus) {
        switch status {
        case .available: self = .available
        case .noAccount: self = .noAccount
        case .restricted: self = .restricted
        case .couldNotDetermine: self = .couldNotDetermine
        case .temporarilyUnavailable: self = .temporarilyUnavailable
        @unknown default: self = .unknown
        }
    }
}

/// Reads the running app's code-signing entitlements (macOS).
///
/// iOS has no public API for it (`SecTask` is not in the iOS SDK; `embedded.mobileprovision`
/// is absent from App Store and TestFlight builds, and the simulator has no profile at all),
/// so on iOS this trusts the build: a build names a container in its Info.plist
/// (`LestudsCloudContainer`) only when its build script also signs it with the matching
/// entitlements. Nothing touches `CKContainer` until the person turns sync on (the account is
/// read only while sync is on), so a mis-built iOS app fails only then.
enum Entitlements {
    static func hasContainer(_ identifier: String) -> Bool {
        #if os(macOS)
        guard let task = SecTaskCreateFromSelf(nil),
            let value = SecTaskCopyValueForEntitlement(
                task, "com.apple.developer.icloud-container-identifiers" as CFString, nil),
            let identifiers = value as? [String],
            identifiers.contains(identifier) || identifiers.contains("*")
        else { return false }
        // `CKContainer` also traps without the CloudKit service entitlement.
        guard let services = SecTaskCopyValueForEntitlement(
            task, "com.apple.developer.icloud-services" as CFString, nil) as? [String]
        else { return false }
        return services.contains("CloudKit") || services.contains("*")
        #else
        return true
        #endif
    }
}

// MARK: Engine

/// The engine's delegate: converts and forwards.
public final class SyncEngineDelegate: CKSyncEngineDelegate {
    let handler: SyncEventHandler

    public init(handler: SyncEventHandler) { self.handler = handler }

    public func handleEvent(_ event: CKSyncEngine.Event, syncEngine: CKSyncEngine) async {
        guard let converted = SyncEngineEvent(event) else { return }
        await handler.handle(converted, control: CKEngineControl(engine: syncEngine, delegate: self))
    }

    public func nextRecordZoneChangeBatch(
        _ context: CKSyncEngine.SendChangesContext, syncEngine: CKSyncEngine
    ) async -> CKSyncEngine.RecordZoneChangeBatch? {
        let scope = context.options.scope
        let control = CKEngineControl(engine: syncEngine, delegate: self)
        let batch = await handler.nextBatch(control: control) { change in scope.contains(change.engineChange) }
        guard let batch else { return nil }
        return CKSyncEngine.RecordZoneChangeBatch(recordsToSave: batch.saves, recordIDsToDelete: batch.deletes)
    }
}

/// `SyncEngineControl` over a real engine. It also keeps the delegate alive: the engine holds
/// its delegate weakly.
final class CKEngineControl: SyncEngineControl {
    private let engine: CKSyncEngine
    private let delegate: SyncEngineDelegate

    init(engine: CKSyncEngine, delegate: SyncEngineDelegate) {
        self.engine = engine
        self.delegate = delegate
    }

    var pendingChanges: [PendingChange] {
        engine.state.pendingRecordZoneChanges.compactMap(PendingChange.init)
    }

    func add(_ changes: [PendingChange]) {
        engine.state.add(pendingRecordZoneChanges: changes.map(\.engineChange))
    }

    func remove(_ changes: [PendingChange]) {
        engine.state.remove(pendingRecordZoneChanges: changes.map(\.engineChange))
    }

    func ensureZone(_ zoneID: CKRecordZone.ID) {
        engine.state.add(pendingDatabaseChanges: [.saveZone(CKRecordZone(zoneID: zoneID))])
    }

    func fetchChanges() async throws { try await engine.fetchChanges() }
    func sendChanges() async throws { try await engine.sendChanges() }
    func cancelOperations() async { await engine.cancelOperations() }
}

extension PendingChange {
    init?(_ change: CKSyncEngine.PendingRecordZoneChange) {
        switch change {
        case .saveRecord(let id): self = .save(id)
        case .deleteRecord(let id): self = .delete(id)
        @unknown default: return nil
        }
    }

    var engineChange: CKSyncEngine.PendingRecordZoneChange {
        switch self {
        case .save(let id): .saveRecord(id)
        case .delete(let id): .deleteRecord(id)
        }
    }
}

extension SyncEngineEvent {
    /// Convert an engine event. The state is JSON of its `Codable` serialization.
    init?(_ event: CKSyncEngine.Event) {
        switch event {
        case .stateUpdate(let update):
            guard let data = try? JSONEncoder().encode(update.stateSerialization) else { return nil }
            self = .stateUpdate(data)
        case .accountChange(let change):
            switch change.changeType {
            case .signIn: self = .accountChange(.signIn)
            case .signOut: self = .accountChange(.signOut)
            case .switchAccounts: self = .accountChange(.switchAccounts)
            @unknown default: self = .accountChange(.switchAccounts)
            }
        case .fetchedDatabaseChanges(let changes):
            self = .fetchedDatabaseChanges(
                deletedZones: changes.deletions.map { ($0.zoneID, ZoneDeletionReason($0.reason)) })
        case .fetchedRecordZoneChanges(let changes):
            self = .fetchedRecordZoneChanges(
                modifications: changes.modifications.map(\.record), deletions: changes.deletions.map(\.recordID))
        case .sentDatabaseChanges(let sent):
            self = .sentDatabaseChanges(failedZoneSaves: sent.failedZoneSaves.map { ($0.zone.zoneID, $0.error) })
        case .sentRecordZoneChanges(let sent):
            self = .sentRecordZoneChanges(
                SentRecords(
                    saved: sent.savedRecords,
                    failedSaves: sent.failedRecordSaves.map { FailedRecordSave(record: $0.record, error: $0.error) },
                    deleted: sent.deletedRecordIDs, failedDeletes: sent.failedRecordDeletes))
        case .willFetchChanges: self = .willFetchChanges
        case .willFetchRecordZoneChanges(let will): self = .willFetchRecordZoneChanges(zoneID: will.zoneID)
        case .didFetchRecordZoneChanges(let did): self = .didFetchRecordZoneChanges(zoneID: did.zoneID, error: did.error)
        case .didFetchChanges: self = .didFetchChanges
        case .willSendChanges: self = .willSendChanges
        case .didSendChanges: self = .didSendChanges
        @unknown default: return nil
        }
    }
}

extension ZoneDeletionReason {
    init(_ reason: CKDatabase.DatabaseChange.Deletion.Reason) {
        switch reason {
        case .deleted: self = .deleted
        case .purged: self = .purged
        case .encryptedDataReset: self = .encryptedDataReset
        @unknown default: self = .purged
        }
    }
}
