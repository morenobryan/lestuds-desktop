import Foundation
import Testing

@testable import LestudsSync

/// The JSON of the store's sync contract, byte for byte where it matters.
@Suite struct ContractTests {
    private func encode<T: Encodable>(_ value: T) throws -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return String(decoding: try encoder.encode(value), as: UTF8.self)
    }

    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try JSONDecoder().decode(type, from: Data(json.utf8))
    }

    @Test func requestsEncodeAsTheContractSays() throws {
        #expect(try encode(SyncRequest.status) == #"{"call":"status"}"#)
        #expect(try encode(SyncRequest.enable) == #"{"call":"enable"}"#)
        #expect(try encode(SyncRequest.disable) == #"{"call":"disable"}"#)
        #expect(try encode(SyncRequest.reset) == #"{"call":"reset"}"#)
        #expect(try encode(SyncRequest.pendingIDs) == #"{"call":"pending_ids"}"#)
        #expect(try encode(SyncRequest.loadState) == #"{"call":"load_state"}"#)
        #expect(try encode(SyncRequest.pending(limit: 50)) == #"{"call":"pending","limit":50}"#)
        #expect(try encode(SyncRequest.pending(limit: nil)) == #"{"call":"pending"}"#)
        #expect(try encode(SyncRequest.failed(kind: .item, id: "u1")) == #"{"call":"failed","id":"u1","kind":"item"}"#)
        #expect(try encode(SyncRequest.saveState("QUJD")) == #"{"call":"save_state","state":"QUJD"}"#)
        #expect(try encode(SyncRequest.saveState(nil)) == #"{"call":"save_state","state":null}"#)
        #expect(
            try encode(SyncRequest.sent(acks: [SyncAck(kind: .section, id: "s1", modifiedAt: 7, systemFields: "QQ==")]))
                == #"{"acks":[{"id":"s1","kind":"section","modified_at":7,"system_fields":"QQ=="}],"call":"sent"}"#)
    }

    @Test func anApplyEmbedsThePayloadAsAnObject() throws {
        let record = SyncRecord(
            kind: .progress, id: "u1", modifiedAt: 9,
            payload: Data(#"{"progress":0.5,"position_hint":null,"last_opened_at":"2026-12-02T09:00:00Z"}"#.utf8), systemFields: nil)
        let text = try encode(SyncRequest.apply(records: [record]))
        #expect(
            text == #"{"call":"apply","records":[{"deleted":false,"id":"u1","kind":"progress","modified_at":9,"payload":{"last_opened_at":"2026-12-02T09:00:00Z","position_hint":null,"progress":0.5},"system_fields":null}]}"#)
    }

    @Test func requestsRoundTrip() throws {
        let requests: [SyncRequest] = [
            .status, .enable, .disable, .reset, .pendingIDs, .loadState, .pending(limit: 3),
            .failed(kind: .content, id: "x"), .saveState(nil), .saveState("abc"),
            .sent(acks: [SyncAck(kind: .item, id: "a", modifiedAt: 1)]),
            .apply(records: [Fixtures.item(), Fixtures.tombstone()]),
        ]
        for request in requests {
            // Payload bytes are canonicalised (sorted keys), so compare the wire text.
            let back = try decode(SyncRequest.self, try encode(request))
            #expect(try encode(back) == encode(request))
        }
    }

    @Test func responsesDecodeFromTheContractExamples() throws {
        #expect(
            try decode(SyncResponse.self, #"{"result":"status","enabled":true,"pending":3,"failed":1,"deferred":2,"has_state":true,"last_sent_at":5,"last_applied_at":null}"#)
                == .status(SyncStoreStatus(enabled: true, pending: 3, failed: 1, deferred: 2, hasState: true, lastSentAt: 5, lastAppliedAt: nil)))
        #expect(try decode(SyncResponse.self, #"{"result":"ok"}"#) == .ok)
        #expect(try decode(SyncResponse.self, #"{"result":"state","state":null}"#) == .state(nil))
        #expect(try decode(SyncResponse.self, #"{"result":"state","state":"QUJD"}"#) == .state("QUJD"))
        #expect(
            try decode(SyncResponse.self, #"{"result":"pending_ids","ids":[{"kind":"item","id":"a","modified_at":4,"deleted":false}]}"#)
                == .pendingIDs([PendingID(kind: .item, id: "a", modifiedAt: 4, deleted: false)]))
        let applied = try decode(
            SyncResponse.self,
            #"{"result":"applied","applied":2,"deferred":1,"dropped":1,"local_won":[{"kind":"item","id":"a"}],"dropped_records":[{"kind":"item","id":"b","reason":"bad"}]}"#)
        #expect(
            applied == .applied(ApplyReport(applied: 2, deferred: 1, dropped: 1, localWon: [RecordRef(kind: .item, id: "a")], droppedRecords: [DroppedRecord(kind: .item, id: "b", reason: "bad")])))
    }

    @Test func pendingRecordsKeepTheirPayloadAsRawJSON() throws {
        let response = try decode(
            SyncResponse.self,
            #"{"result":"pending","records":[{"kind":"item","id":"a","modified_at":4,"deleted":false,"payload":{"title":"T","n":3,"f":1.5,"ok":true,"none":null},"system_fields":"QUJD"},{"kind":"item","id":"b","modified_at":5,"deleted":true,"payload":null,"system_fields":null}]}"#)
        guard case .pending(let records) = response else { Issue.record("not pending"); return }
        #expect(records.count == 2)
        let payload = try #require(records[0].payload)
        #expect(try JSONValue(json: payload) == .object(["title": .string("T"), "n": .int(3), "f": .double(1.5), "ok": .bool(true), "none": .null]))
        #expect(records[0].systemFields == "QUJD")
        #expect(records[1].deleted)
        #expect(records[1].payload == nil)
    }

    @Test func largeIntegersKeepTheirPrecision() throws {
        let record = try decode(SyncRecord.self, #"{"kind":"item","id":"a","modified_at":1765300000123,"payload":{"added":9007199254740993}}"#)
        #expect(record.modifiedAt == 1_765_300_000_123)
        #expect(String(decoding: try #require(record.payload), as: UTF8.self) == #"{"added":9007199254740993}"#)
    }
}

@Suite struct EnvelopeStoreTests {
    final class Wire: @unchecked Sendable {
        private let lock = NSLock()
        private var sentBodies: [String] = []
        var bodies: [String] { lock.withLock { sentBodies } }
        let reply: String
        init(reply: String) { self.reply = reply }
        func transport(_ body: String) async throws -> String {
            lock.withLock { sentBodies.append(body) }
            return reply
        }
    }

    @Test func theMacSendsTheBareRequest() async throws {
        let wire = Wire(reply: #"{"type":"sync","response":{"result":"ok"}}"#)
        let store = EnvelopeSyncStore(wrapsRequest: false) { try await wire.transport($0) }
        try await store.enable()
        #expect(wire.bodies == [#"{"call":"enable"}"#])
    }

    @Test func theiPhoneWrapsTheRequest() async throws {
        let wire = Wire(reply: #"{"type":"sync","response":{"result":"pending_ids","ids":[]}}"#)
        let store = EnvelopeSyncStore(wrapsRequest: true) { try await wire.transport($0) }
        #expect(try await store.pendingIDs().isEmpty)
        #expect(wire.bodies == [#"{"request":{"call":"pending_ids"},"type":"sync"}"#] || wire.bodies == [#"{"type":"sync","request":{"call":"pending_ids"}}"#])
    }

    @Test func anErrorEnvelopeThrowsTheStoresMessage() async {
        let store = EnvelopeSyncStore(wrapsRequest: false) { _ in #"{"type":"error","message":"the database is locked"}"# }
        await #expect(throws: SyncStoreError.store("the database is locked")) { _ = try await store.status() }
    }

    @Test func garbageIsMalformedAndAMismatchedResponseIsCaught() async {
        let garbage = EnvelopeSyncStore(wrapsRequest: false) { _ in "not json" }
        await #expect(throws: SyncStoreError.self) { _ = try await garbage.status() }
        let wrong = EnvelopeSyncStore(wrapsRequest: false) { _ in #"{"type":"sync","response":{"result":"ok"}}"# }
        await #expect(throws: SyncStoreError.unexpectedResponse("status")) { _ = try await wrong.status() }
    }
}
