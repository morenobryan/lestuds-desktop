// SyncRecord <-> CKRecord. Pure and local: nothing here talks to iCloud, so it is tested
// without an account.
//
// Layout (design spec, "CloudKit"): record type = kind, record name = "<kind>.<uuid>", zone
// "Lestuds" in the private database. The payload JSON is an encrypted field (end-to-end
// encrypted under Advanced Data Protection) beside a plain `modifiedAt`. `content` records
// carry their payload as a CKAsset because records are limited to 1 MB; any other kind whose
// payload is unusually large does the same.
import CloudKit
import Foundation

public enum RecordMapperError: Error, Sendable, Equatable, LocalizedError {
    case notOurRecord(String)
    case missingPayload(RecordRef)
    case missingAsset(RecordRef)
    case missingTombstonePayload

    public var errorDescription: String? {
        switch self {
        case .notOurRecord(let name): "Record \(name) is not a Lestuds record."
        case .missingPayload(let ref): "Record \(ref.kind.rawValue).\(ref.id) has no payload."
        case .missingAsset(let ref): "Record \(ref.kind.rawValue).\(ref.id) has no readable asset."
        case .missingTombstonePayload: "A live record has no payload."
        }
    }
}

public struct RecordMapper: Sendable {
    public static let zoneName = "Lestuds"
    /// Encrypted field: the payload JSON.
    public static let payloadKey = "payload"
    /// Plain field: the change time in unix milliseconds.
    public static let modifiedAtKey = "modifiedAt"
    /// Plain field: the payload JSON as a file, for `content` and any oversized payload.
    public static let assetKey = "payloadAsset"
    /// Above this many bytes a payload goes into an asset instead of the encrypted field.
    public static let inlineLimit = 400_000

    public let zoneID: CKRecordZone.ID

    public init(zoneID: CKRecordZone.ID = CKRecordZone.ID(zoneName: Self.zoneName, ownerName: CKCurrentUserDefaultName)) {
        self.zoneID = zoneID
    }

    // MARK: Identity

    public func recordID(kind: SyncKind, id: String) -> CKRecord.ID {
        CKRecord.ID(recordName: "\(kind.rawValue).\(id)", zoneID: zoneID)
    }

    public func recordID(for ref: RecordRef) -> CKRecord.ID { recordID(kind: ref.kind, id: ref.id) }

    /// The kind and uuid a record name spells, or nil when it is not one of ours.
    public func ref(for recordID: CKRecord.ID) -> RecordRef? {
        guard recordID.zoneID.zoneName == zoneID.zoneName else { return nil }
        let name = recordID.recordName
        guard let dot = name.firstIndex(of: "."),
            let kind = SyncKind(rawValue: String(name[..<dot]))
        else { return nil }
        let id = String(name[name.index(after: dot)...])
        return id.isEmpty ? nil : RecordRef(kind: kind, id: id)
    }

    // MARK: System fields (the change tag)

    /// The record's metadata (id, change tag, creation and modification stamps), base64 text.
    public func encodeSystemFields(_ record: CKRecord) -> String {
        let archiver = NSKeyedArchiver(requiringSecureCoding: true)
        record.encodeSystemFields(with: archiver)
        archiver.finishEncoding()
        return archiver.encodedData.base64EncodedString()
    }

    /// A record rebuilt from `encodeSystemFields` output. It carries the change tag but none
    /// of the fields. Nil when the text is not valid.
    public func decodeSystemFields(_ base64: String) -> CKRecord? {
        guard let data = Data(base64Encoded: base64),
            let unarchiver = try? NSKeyedUnarchiver(forReadingFrom: data)
        else { return nil }
        unarchiver.requiresSecureCoding = true
        defer { unarchiver.finishDecoding() }
        return CKRecord(coder: unarchiver)
    }

    // MARK: To CloudKit

    /// The CKRecord to save for `record`. With stored system fields (and `useSystemFields`) the
    /// record is rebuilt from them, so the save carries the change tag of the server's copy.
    /// A `content` payload is written to a temp file owned by `assets`.
    public func makeRecord(
        from record: SyncRecord, assets: AssetStaging, useSystemFields: Bool = true
    ) throws -> CKRecord {
        guard !record.deleted, let payload = record.payload else { throw RecordMapperError.missingTombstonePayload }
        let id = recordID(for: record.ref)
        var base: CKRecord?
        if useSystemFields, let fields = record.systemFields, let rebuilt = decodeSystemFields(fields),
            rebuilt.recordID == id, rebuilt.recordType == record.kind.rawValue
        {
            base = rebuilt
        }
        let out = base ?? CKRecord(recordType: record.kind.rawValue, recordID: id)
        out[Self.modifiedAtKey] = NSNumber(value: record.modifiedAt)
        if record.kind == .content || payload.count > Self.inlineLimit {
            let url = try assets.stage(payload)
            out[Self.assetKey] = CKAsset(fileURL: url)
            out.encryptedValues[Self.payloadKey] = nil
        } else {
            out.encryptedValues[Self.payloadKey] = payload
            out[Self.assetKey] = nil
        }
        return out
    }

    // MARK: From CloudKit

    /// The store's record for a fetched CKRecord: its payload, change time and system fields.
    public func syncRecord(from record: CKRecord) throws -> SyncRecord {
        guard let ref = ref(for: record.recordID), record.recordType == ref.kind.rawValue else {
            throw RecordMapperError.notOurRecord(record.recordID.recordName)
        }
        let payload: Data
        if let inline = record.encryptedValues[Self.payloadKey] as? Data {
            payload = inline
        } else if let asset = record[Self.assetKey] as? CKAsset {
            guard let url = asset.fileURL, let data = try? Data(contentsOf: url) else {
                throw RecordMapperError.missingAsset(ref)
            }
            payload = data
        } else {
            throw RecordMapperError.missingPayload(ref)
        }
        let modifiedAt = (record[Self.modifiedAtKey] as? NSNumber)?.int64Value ?? 0
        return SyncRecord(
            kind: ref.kind, id: ref.id, modifiedAt: modifiedAt, deleted: false, payload: payload,
            systemFields: encodeSystemFields(record))
    }

    /// The store's tombstone for a record CloudKit deleted. CloudKit reports no deletion time,
    /// so `modifiedAt` is 0, which the merge treats as beating any pending local edit.
    public func tombstone(for recordID: CKRecord.ID) -> SyncRecord? {
        guard let ref = ref(for: recordID) else { return nil }
        return SyncRecord(kind: ref.kind, id: ref.id, modifiedAt: 0, deleted: true)
    }

    /// The `modifiedAt` a (saved or fetched) record carries.
    public func modifiedAt(of record: CKRecord) -> Int64? {
        (record[Self.modifiedAtKey] as? NSNumber)?.int64Value
    }
}

/// Temp files for CKAssets. CloudKit reads the file while the batch is sent, so each file
/// lives until the send finishes (`cleanup`), then goes.
public final class AssetStaging: Sendable {
    private let directory: URL
    private let urls = Locked<[URL]>([])

    public init(directory: URL = FileManager.default.temporaryDirectory.appending(path: "lestuds-sync-assets", directoryHint: .isDirectory)) {
        self.directory = directory
    }

    /// Write `data` to a fresh file and remember it.
    public func stage(_ data: Data) throws -> URL {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appending(path: "\(UUID().uuidString).json")
        try data.write(to: url, options: .atomic)
        urls.withLock { $0.append(url) }
        return url
    }

    /// Delete every staged file.
    public func cleanup() {
        let staged = urls.withLock { current in
            defer { current.removeAll() }
            return current
        }
        for url in staged { try? FileManager.default.removeItem(at: url) }
    }

    /// Delete everything in the staging directory, including files an earlier run left behind.
    public func purge() {
        urls.withLock { $0.removeAll() }
        try? FileManager.default.removeItem(at: directory)
    }

    /// How many staged files are still on disk (for tests).
    var stagedCount: Int { urls.withLock { $0.count } }
}

/// A value behind a lock. `OSAllocatedUnfairLock` would do; this keeps the package free of
/// `os` for the types that do not log.
final class Locked<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value
    init(_ value: Value) { self.value = value }
    func withLock<T>(_ body: (inout Value) throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body(&value)
    }
}
