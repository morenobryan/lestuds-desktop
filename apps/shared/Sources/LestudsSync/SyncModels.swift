// The values of the store's sync contract (docs/superpowers/specs/2026-12-09-lestuds-m10-mobile-contract.md,
// "Sync API"). `crates/lestuds-store/src/sync` is the authority; these mirror it field for field.
import Foundation

/// What a synced record is. A record's type in CloudKit is its kind.
public enum SyncKind: String, Sendable, Codable, CaseIterable, Hashable {
    case section
    case item
    case progress
    case content
}

/// A record's identity: its kind and uuid text.
public struct RecordRef: Sendable, Hashable, Codable {
    public var kind: SyncKind
    public var id: String

    public init(kind: SyncKind, id: String) {
        self.kind = kind
        self.id = id
    }
}

/// One record as the store sees it. `payload` is raw JSON (the typed payload of the kind);
/// a tombstone has `deleted` and no payload. `modifiedAt` is unix milliseconds.
public struct SyncRecord: Sendable, Equatable, Codable {
    public var kind: SyncKind
    public var id: String
    public var modifiedAt: Int64
    public var deleted: Bool
    public var payload: Data?
    /// CloudKit's encoded system fields (the change tag), base64 text.
    public var systemFields: String?

    public init(
        kind: SyncKind, id: String, modifiedAt: Int64, deleted: Bool = false,
        payload: Data? = nil, systemFields: String? = nil
    ) {
        self.kind = kind
        self.id = id
        self.modifiedAt = modifiedAt
        self.deleted = deleted
        self.payload = payload
        self.systemFields = systemFields
    }

    public var ref: RecordRef { RecordRef(kind: kind, id: id) }

    private enum Keys: String, CodingKey {
        case kind, id, deleted, payload
        case modifiedAt = "modified_at"
        case systemFields = "system_fields"
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        kind = try c.decode(SyncKind.self, forKey: .kind)
        id = try c.decode(String.self, forKey: .id)
        modifiedAt = try c.decode(Int64.self, forKey: .modifiedAt)
        deleted = try c.decodeIfPresent(Bool.self, forKey: .deleted) ?? false
        let tree = try c.decodeIfPresent(JSONValue.self, forKey: .payload)
        payload = try tree.flatMap { value in
            if case .null = value { return nil }
            return try value.json()
        }
        systemFields = try c.decodeIfPresent(String.self, forKey: .systemFields)
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(kind, forKey: .kind)
        try c.encode(id, forKey: .id)
        try c.encode(modifiedAt, forKey: .modifiedAt)
        try c.encode(deleted, forKey: .deleted)
        if let payload { try c.encode(JSONValue(json: payload), forKey: .payload) }
        try c.encode(systemFields, forKey: .systemFields)
    }
}

/// The server accepted a record: the `modified_at` that was sent and the server's system fields.
public struct SyncAck: Sendable, Equatable, Codable {
    public var kind: SyncKind
    public var id: String
    public var modifiedAt: Int64
    public var systemFields: String?

    public init(kind: SyncKind, id: String, modifiedAt: Int64, systemFields: String? = nil) {
        self.kind = kind
        self.id = id
        self.modifiedAt = modifiedAt
        self.systemFields = systemFields
    }

    private enum Keys: String, CodingKey {
        case kind, id
        case modifiedAt = "modified_at"
        case systemFields = "system_fields"
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        kind = try c.decode(SyncKind.self, forKey: .kind)
        id = try c.decode(String.self, forKey: .id)
        modifiedAt = try c.decode(Int64.self, forKey: .modifiedAt)
        systemFields = try c.decodeIfPresent(String.self, forKey: .systemFields)
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(kind, forKey: .kind)
        try c.encode(id, forKey: .id)
        try c.encode(modifiedAt, forKey: .modifiedAt)
        try c.encode(systemFields, forKey: .systemFields)
    }
}

/// A pending record's identity and age, without its payload.
public struct PendingID: Sendable, Equatable, Codable {
    public var kind: SyncKind
    public var id: String
    public var modifiedAt: Int64
    public var deleted: Bool

    public init(kind: SyncKind, id: String, modifiedAt: Int64, deleted: Bool) {
        self.kind = kind
        self.id = id
        self.modifiedAt = modifiedAt
        self.deleted = deleted
    }

    public var ref: RecordRef { RecordRef(kind: kind, id: id) }

    private enum Keys: String, CodingKey {
        case kind, id, deleted
        case modifiedAt = "modified_at"
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        kind = try c.decode(SyncKind.self, forKey: .kind)
        id = try c.decode(String.self, forKey: .id)
        modifiedAt = try c.decode(Int64.self, forKey: .modifiedAt)
        deleted = try c.decode(Bool.self, forKey: .deleted)
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(kind, forKey: .kind)
        try c.encode(id, forKey: .id)
        try c.encode(modifiedAt, forKey: .modifiedAt)
        try c.encode(deleted, forKey: .deleted)
    }
}

/// The state of sync on this device (`status`).
public struct SyncStoreStatus: Sendable, Equatable, Codable {
    public var enabled: Bool
    public var pending: Int
    public var failed: Int
    public var deferred: Int
    public var hasState: Bool
    public var lastSentAt: Int64?
    public var lastAppliedAt: Int64?

    public init(
        enabled: Bool, pending: Int = 0, failed: Int = 0, deferred: Int = 0, hasState: Bool = false,
        lastSentAt: Int64? = nil, lastAppliedAt: Int64? = nil
    ) {
        self.enabled = enabled
        self.pending = pending
        self.failed = failed
        self.deferred = deferred
        self.hasState = hasState
        self.lastSentAt = lastSentAt
        self.lastAppliedAt = lastAppliedAt
    }

    private enum Keys: String, CodingKey {
        case enabled, pending, failed, deferred
        case hasState = "has_state"
        case lastSentAt = "last_sent_at"
        case lastAppliedAt = "last_applied_at"
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        enabled = try c.decode(Bool.self, forKey: .enabled)
        pending = try c.decodeIfPresent(Int.self, forKey: .pending) ?? 0
        failed = try c.decodeIfPresent(Int.self, forKey: .failed) ?? 0
        deferred = try c.decodeIfPresent(Int.self, forKey: .deferred) ?? 0
        hasState = try c.decodeIfPresent(Bool.self, forKey: .hasState) ?? false
        lastSentAt = try c.decodeIfPresent(Int64.self, forKey: .lastSentAt)
        lastAppliedAt = try c.decodeIfPresent(Int64.self, forKey: .lastAppliedAt)
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(enabled, forKey: .enabled)
        try c.encode(pending, forKey: .pending)
        try c.encode(failed, forKey: .failed)
        try c.encode(deferred, forKey: .deferred)
        try c.encode(hasState, forKey: .hasState)
        try c.encode(lastSentAt, forKey: .lastSentAt)
        try c.encode(lastAppliedAt, forKey: .lastAppliedAt)
    }
}

/// A record the store refused to apply, with its reason (for the log).
public struct DroppedRecord: Sendable, Equatable, Codable {
    public var kind: SyncKind
    public var id: String
    public var reason: String

    public init(kind: SyncKind, id: String, reason: String) {
        self.kind = kind
        self.id = id
        self.reason = reason
    }
}

/// What one `apply` did.
public struct ApplyReport: Sendable, Equatable, Codable {
    public var applied: Int
    public var deferred: Int
    public var dropped: Int
    /// Records for which the local copy won. They stay queued, and the host sends them again.
    public var localWon: [RecordRef]
    public var droppedRecords: [DroppedRecord]

    public init(
        applied: Int = 0, deferred: Int = 0, dropped: Int = 0, localWon: [RecordRef] = [],
        droppedRecords: [DroppedRecord] = []
    ) {
        self.applied = applied
        self.deferred = deferred
        self.dropped = dropped
        self.localWon = localWon
        self.droppedRecords = droppedRecords
    }

    private enum Keys: String, CodingKey {
        case applied, deferred, dropped
        case localWon = "local_won"
        case droppedRecords = "dropped_records"
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        applied = try c.decodeIfPresent(Int.self, forKey: .applied) ?? 0
        deferred = try c.decodeIfPresent(Int.self, forKey: .deferred) ?? 0
        dropped = try c.decodeIfPresent(Int.self, forKey: .dropped) ?? 0
        localWon = try c.decodeIfPresent([RecordRef].self, forKey: .localWon) ?? []
        droppedRecords = try c.decodeIfPresent([DroppedRecord].self, forKey: .droppedRecords) ?? []
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(applied, forKey: .applied)
        try c.encode(deferred, forKey: .deferred)
        try c.encode(dropped, forKey: .dropped)
        try c.encode(localWon, forKey: .localWon)
        try c.encode(droppedRecords, forKey: .droppedRecords)
    }
}
