import CloudKit
import Foundation
import Testing

@testable import LestudsSync

@Suite struct RecordMapperTests {
    let mapper = RecordMapper()
    let assets = AssetStaging(directory: FileManager.default.temporaryDirectory.appending(path: "lestuds-mapper-\(UUID().uuidString)"))

    private func sameJSON(_ a: Data?, _ b: Data?) throws -> Bool {
        guard let a, let b else { return a == nil && b == nil }
        return try JSONValue(json: a) == JSONValue(json: b)
    }

    @Test func recordIDsFollowTheNamingRule() {
        let id = mapper.recordID(kind: .item, id: Fixtures.uuidA)
        #expect(id.recordName == "item.\(Fixtures.uuidA)")
        #expect(id.zoneID.zoneName == "Lestuds")
        #expect(id.zoneID.ownerName == CKCurrentUserDefaultName)
        #expect(mapper.ref(for: id) == RecordRef(kind: .item, id: Fixtures.uuidA))
    }

    @Test func foreignRecordNamesAreNotOurs() {
        let zone = mapper.zoneID
        #expect(mapper.ref(for: CKRecord.ID(recordName: "thing.123", zoneID: zone)) == nil)
        #expect(mapper.ref(for: CKRecord.ID(recordName: "item.", zoneID: zone)) == nil)
        #expect(mapper.ref(for: CKRecord.ID(recordName: "item", zoneID: zone)) == nil)
        let otherZone = CKRecordZone.ID(zoneName: "Other", ownerName: CKCurrentUserDefaultName)
        #expect(mapper.ref(for: CKRecord.ID(recordName: "item.\(Fixtures.uuidA)", zoneID: otherZone)) == nil)
        #expect(throws: RecordMapperError.self) {
            try mapper.syncRecord(from: CKRecord(recordType: "thing", recordID: CKRecord.ID(recordName: "thing.1", zoneID: zone)))
        }
    }

    @Test(arguments: [Fixtures.item(), Fixtures.section(), Fixtures.progress()])
    func inlineKindsRoundTripThroughTheEncryptedField(record: SyncRecord) throws {
        let ck = try mapper.makeRecord(from: record, assets: assets)
        #expect(ck.recordType == record.kind.rawValue)
        #expect(ck.recordID.recordName == "\(record.kind.rawValue).\(record.id)")
        #expect(ck.encryptedValues[RecordMapper.payloadKey] as? Data == record.payload)
        #expect(ck[RecordMapper.assetKey] == nil)
        #expect((ck[RecordMapper.modifiedAtKey] as? NSNumber)?.int64Value == record.modifiedAt)
        #expect(assets.stagedCount == 0)

        let back = try mapper.syncRecord(from: ck)
        #expect(back.kind == record.kind)
        #expect(back.id == record.id)
        #expect(back.modifiedAt == record.modifiedAt)
        #expect(!back.deleted)
        #expect(try sameJSON(back.payload, record.payload))
        #expect(back.systemFields != nil)
    }

    @Test func contentTravelsAsAnAssetAndTheFileIsCleanedUp() throws {
        let record = Fixtures.content(size: 5000)
        let ck = try mapper.makeRecord(from: record, assets: assets)
        let asset = try #require(ck[RecordMapper.assetKey] as? CKAsset)
        let url = try #require(asset.fileURL)
        #expect(FileManager.default.fileExists(atPath: url.path))
        #expect(ck.encryptedValues[RecordMapper.payloadKey] == nil)
        #expect(assets.stagedCount == 1)

        let back = try mapper.syncRecord(from: ck)
        #expect(back.kind == .content)
        #expect(try sameJSON(back.payload, record.payload))

        assets.cleanup()
        #expect(!FileManager.default.fileExists(atPath: url.path))
        #expect(assets.stagedCount == 0)
    }

    @Test func anOversizedInlinePayloadFallsBackToAnAsset() throws {
        let big = String(repeating: "n", count: RecordMapper.inlineLimit + 10)
        let record = SyncRecord(kind: .item, id: Fixtures.uuidA, modifiedAt: 5, payload: Fixtures.json(#"{"title":"t","notes":"\#(big)"}"#))
        let ck = try mapper.makeRecord(from: record, assets: assets)
        #expect(ck[RecordMapper.assetKey] is CKAsset)
        #expect(ck.encryptedValues[RecordMapper.payloadKey] == nil)
        #expect(try sameJSON(mapper.syncRecord(from: ck).payload, record.payload))
        assets.cleanup()
    }

    @Test func aRecordWithoutAPayloadOrAssetIsRefused() {
        let ck = CKRecord(recordType: "item", recordID: Fixtures.recordID(.item))
        #expect(throws: RecordMapperError.missingPayload(RecordRef(kind: .item, id: Fixtures.uuidA))) {
            try mapper.syncRecord(from: ck)
        }
    }

    @Test func systemFieldsRoundTripKeepsTheRecordIdentity() throws {
        let original = try mapper.makeRecord(from: Fixtures.item(), assets: assets)
        let text = mapper.encodeSystemFields(original)
        #expect(Data(base64Encoded: text) != nil)
        let rebuilt = try #require(mapper.decodeSystemFields(text))
        #expect(rebuilt.recordID == original.recordID)
        #expect(rebuilt.recordType == original.recordType)
        // System fields carry the metadata, not the fields.
        #expect(rebuilt.allKeys().isEmpty)
        #expect(mapper.decodeSystemFields("not base64!") == nil)
        #expect(mapper.decodeSystemFields(Data("garbage".utf8).base64EncodedString()) == nil)
    }

    @Test func storedSystemFieldsRebuildTheRecordBeforeFieldsAreSet() throws {
        let server = try mapper.makeRecord(from: Fixtures.item(at: 10), assets: assets)
        let fields = mapper.encodeSystemFields(server)
        let outgoing = try mapper.makeRecord(from: Fixtures.item(at: 20, systemFields: fields), assets: assets)
        #expect(outgoing.recordID == server.recordID)
        #expect(mapper.modifiedAt(of: outgoing) == 20)
        // Fields reflect the new version, and only they are marked changed.
        #expect(outgoing.changedKeys().contains(RecordMapper.modifiedAtKey))
    }

    @Test func systemFieldsForAnotherRecordAreIgnored() throws {
        let other = try mapper.makeRecord(from: Fixtures.item(Fixtures.uuidB), assets: assets)
        let fields = mapper.encodeSystemFields(other)
        let record = try mapper.makeRecord(from: Fixtures.item(Fixtures.uuidA, systemFields: fields), assets: assets)
        #expect(record.recordID.recordName == "item.\(Fixtures.uuidA)")
        let ignored = try mapper.makeRecord(from: Fixtures.item(systemFields: mapper.encodeSystemFields(try mapper.makeRecord(from: Fixtures.item(), assets: assets))), assets: assets, useSystemFields: false)
        #expect(ignored.recordID.recordName == "item.\(Fixtures.uuidA)")
        #expect(mapper.decodeSystemFields(fields)?.recordType == "item")
    }

    @Test func tombstonesCarryNoPayloadAndTimeZero() throws {
        let id = Fixtures.recordID(.progress)
        let tomb = try #require(mapper.tombstone(for: id))
        #expect(tomb.kind == .progress)
        #expect(tomb.id == Fixtures.uuidA)
        #expect(tomb.deleted)
        #expect(tomb.modifiedAt == 0)
        #expect(tomb.payload == nil)
        #expect(tomb.systemFields == nil)
        let json = try String(decoding: JSONEncoder().encode(tomb), as: UTF8.self)
        #expect(!json.contains("payload"))
        #expect(json.contains(#""modified_at":0"#))
        #expect(json.contains(#""deleted":true"#))
        #expect(mapper.tombstone(for: CKRecord.ID(recordName: "x.1", zoneID: mapper.zoneID)) == nil)
    }

    @Test func aTombstoneCannotBecomeARecord() {
        #expect(throws: RecordMapperError.missingTombstonePayload) {
            try mapper.makeRecord(from: Fixtures.tombstone(), assets: assets)
        }
    }
}
