// The part of CKSyncEngine the logic needs, as plain values and one small protocol.
//
// CKSyncEngine's event types can't be built outside CloudKit, so `CloudKitEngine.swift` (the
// only file that touches the engine) converts each event into one of these, and everything
// else (the event handler, the coordinator) works on them. Tests build the events by hand and
// drive the handler against a fake control.
import CloudKit
import Foundation

/// A change waiting to be sent: a save or a delete of one record.
public enum PendingChange: Sendable, Hashable {
    case save(CKRecord.ID)
    case delete(CKRecord.ID)

    public var recordID: CKRecord.ID {
        switch self {
        case .save(let id), .delete(let id): id
        }
    }
}

/// How the iCloud account changed (`CKSyncEngine.Event.AccountChange.ChangeType`).
public enum AccountChange: Sendable, Equatable {
    case signIn
    case signOut
    case switchAccounts
}

/// Why CloudKit removed a zone (`CKDatabase.DatabaseChange.Deletion.Reason`).
public enum ZoneDeletionReason: Sendable, Equatable {
    /// The user deleted the data from iCloud settings.
    case deleted
    /// CloudKit purged it, for example after the user turned iCloud off for the app.
    case purged
    /// The user reset encrypted data.
    case encryptedDataReset
}

public struct FailedRecordSave: Sendable {
    public var record: CKRecord
    public var error: CKError
    public init(record: CKRecord, error: CKError) {
        self.record = record
        self.error = error
    }
}

public struct SentRecords: Sendable {
    public var saved: [CKRecord]
    public var failedSaves: [FailedRecordSave]
    public var deleted: [CKRecord.ID]
    public var failedDeletes: [CKRecord.ID: CKError]

    public init(
        saved: [CKRecord] = [], failedSaves: [FailedRecordSave] = [], deleted: [CKRecord.ID] = [],
        failedDeletes: [CKRecord.ID: CKError] = [:]
    ) {
        self.saved = saved
        self.failedSaves = failedSaves
        self.deleted = deleted
        self.failedDeletes = failedDeletes
    }
}

/// Every `CKSyncEngine.Event`, as values.
public enum SyncEngineEvent: Sendable {
    /// The serialized engine state (JSON of `CKSyncEngine.State.Serialization`).
    case stateUpdate(Data)
    case accountChange(AccountChange)
    case fetchedDatabaseChanges(deletedZones: [(zoneID: CKRecordZone.ID, reason: ZoneDeletionReason)])
    case fetchedRecordZoneChanges(modifications: [CKRecord], deletions: [CKRecord.ID])
    case sentDatabaseChanges(failedZoneSaves: [(zoneID: CKRecordZone.ID, error: CKError)])
    case sentRecordZoneChanges(SentRecords)
    case willFetchChanges
    case willFetchRecordZoneChanges(zoneID: CKRecordZone.ID)
    case didFetchRecordZoneChanges(zoneID: CKRecordZone.ID, error: CKError?)
    case didFetchChanges
    case willSendChanges
    case didSendChanges
}

/// What the handler asks the engine to do. `CloudKitEngine.swift` implements it over a real
/// CKSyncEngine; tests implement it with a fake.
public protocol SyncEngineControl: Sendable {
    /// The engine's pending record changes.
    var pendingChanges: [PendingChange] { get }
    func add(_ changes: [PendingChange])
    func remove(_ changes: [PendingChange])
    /// Ask CloudKit to create the zone (saving an existing zone is harmless).
    func ensureZone(_ zoneID: CKRecordZone.ID)
    func fetchChanges() async throws
    func sendChanges() async throws
    /// Cancel what the engine is doing before it is dropped. Optional: the default does nothing.
    func cancelOperations() async
}

extension SyncEngineControl {
    public func cancelOperations() async {}
}

/// The records and deletions to send in one request.
public struct OutgoingBatch: Sendable {
    public var saves: [CKRecord]
    public var deletes: [CKRecord.ID]

    public init(saves: [CKRecord] = [], deletes: [CKRecord.ID] = []) {
        self.saves = saves
        self.deletes = deletes
    }

    public var isEmpty: Bool { saves.isEmpty && deletes.isEmpty }
}
