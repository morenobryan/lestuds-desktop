import CloudKit
import Foundation

@testable import LestudsSync

/// A store that records every request and answers from settable state.
final class FakeSyncStore: SyncStore, @unchecked Sendable {
    struct State {
        var requests: [SyncRequest] = []
        var pending: [SyncRecord] = []
        /// Overrides the ids derived from `pending` when set.
        var pendingIDs: [PendingID]?
        var status = SyncStoreStatus(enabled: false)
        var savedState: String?
        var applyReport = ApplyReport()
        var failingCalls: Set<String> = []
        var failApplyTimes = 0
    }

    struct Boom: Error, LocalizedError { var errorDescription: String? { "boom" } }

    private let lock = NSLock()
    private var state = State()

    func modify(_ body: (inout State) -> Void) {
        lock.lock()
        defer { lock.unlock() }
        body(&state)
    }

    func read<T>(_ body: (State) -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body(state)
    }

    var requests: [SyncRequest] { read { $0.requests } }

    func appliedBatches() -> [[SyncRecord]] {
        requests.compactMap { if case .apply(let records) = $0 { records } else { nil } }
    }

    func sentAcks() -> [SyncAck] {
        requests.flatMap { request -> [SyncAck] in if case .sent(let acks) = request { acks } else { [] } }
    }

    func failedRefs() -> [RecordRef] {
        requests.compactMap { if case .failed(let kind, let id) = $0 { RecordRef(kind: kind, id: id) } else { nil } }
    }

    func count(_ name: String) -> Int { requests.filter { Self.name($0) == name }.count }

    static func name(_ request: SyncRequest) -> String {
        switch request {
        case .status: "status"
        case .enable: "enable"
        case .disable: "disable"
        case .pending: "pending"
        case .pendingIDs: "pending_ids"
        case .sent: "sent"
        case .apply: "apply"
        case .failed: "failed"
        case .loadState: "load_state"
        case .saveState: "save_state"
        case .reset: "reset"
        }
    }

    func call(_ request: SyncRequest) async throws -> SyncResponse {
        try respond(request)
    }

    private func respond(_ request: SyncRequest) throws -> SyncResponse {
        let name = Self.name(request)
        lock.lock()
        defer { lock.unlock() }
        state.requests.append(request)
        if state.failingCalls.contains(name) { throw Boom() }
        switch request {
        case .status: return .status(state.status)
        case .enable:
            state.status.enabled = true
            return .ok
        case .disable:
            state.status.enabled = false
            state.savedState = nil
            return .ok
        case .pending(let limit):
            return .pending(Array(state.pending.prefix(limit ?? 100)))
        case .pendingIDs:
            let ids = state.pendingIDs ?? state.pending.map {
                PendingID(kind: $0.kind, id: $0.id, modifiedAt: $0.modifiedAt, deleted: $0.deleted)
            }
            return .pendingIDs(ids)
        case .sent(let acks):
            let done = Set(acks.map { RecordRef(kind: $0.kind, id: $0.id) })
            state.pending.removeAll { done.contains($0.ref) }
            return .ok
        case .apply:
            if state.failApplyTimes > 0 {
                state.failApplyTimes -= 1
                throw Boom()
            }
            return .applied(state.applyReport)
        case .failed: return .ok
        case .loadState: return .state(state.savedState)
        case .saveState(let value):
            state.savedState = value
            return .ok
        case .reset: return .ok
        }
    }
}

/// An engine that keeps its pending list and counts what it was asked.
final class FakeControl: SyncEngineControl, @unchecked Sendable {
    private let lock = NSLock()
    private var pending: [PendingChange] = []
    private(set) var zoneSaves: [CKRecordZone.ID] = []
    private(set) var fetches = 0
    private(set) var sends = 0
    private(set) var cancels = 0
    var fetchError: (any Error)?

    init(pending: [PendingChange] = []) { self.pending = pending }

    var pendingChanges: [PendingChange] { lock.withLock { pending } }

    func add(_ changes: [PendingChange]) {
        lock.withLock { for change in changes where !pending.contains(change) { pending.append(change) } }
    }

    func remove(_ changes: [PendingChange]) { lock.withLock { pending.removeAll { changes.contains($0) } } }

    func ensureZone(_ zoneID: CKRecordZone.ID) { lock.withLock { zoneSaves.append(zoneID) } }

    func fetchChanges() async throws {
        lock.withLock { fetches += 1 }
        if let fetchError { throw fetchError }
    }

    func sendChanges() async throws { lock.withLock { sends += 1 } }

    func cancelOperations() async { lock.withLock { cancels += 1 } }
}

final class LogCollector: @unchecked Sendable {
    private let lock = NSLock()
    private var lines: [String] = []
    var logger: SyncLogger { SyncLogger { [self] _, message in lock.withLock { lines.append(message) } } }
    var all: [String] { lock.withLock { lines } }
}

final class StatusCollector: @unchecked Sendable {
    private let lock = NSLock()
    private var items: [SyncStatusUpdate] = []
    var sink: SyncStatusSink { SyncStatusSink { [self] update in lock.withLock { items.append(update) } } }
    var updates: [SyncStatusUpdate] { lock.withLock { items } }
}

/// A backend that counts what the coordinator asks of CloudKit.
final class SpyBackend: SyncBackend, @unchecked Sendable {
    private let lock = NSLock()
    private var made: [(state: Data?, handler: SyncEventHandler)] = []
    private var accountCalls = 0
    var control = FakeControl()
    var makeError: (any Error)?
    var account: AccountStatus = .available

    var makeCount: Int { lock.withLock { made.count } }
    var accountCount: Int { lock.withLock { accountCalls } }
    var lastState: Data?? { lock.withLock { made.last.map(\.state) } }
    var lastHandler: SyncEventHandler? { lock.withLock { made.last?.handler } }

    func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl {
        if let makeError { throw makeError }
        lock.withLock { made.append((stateData, handler)) }
        return control
    }

    func accountStatus() async -> AccountStatus {
        lock.withLock { accountCalls += 1 }
        return account
    }
}

enum Fixtures {
    static let zone = RecordMapper().zoneID
    static let uuidA = "0b1f6f0e-6d56-4c1b-8d0a-111111111111"
    static let uuidB = "0b1f6f0e-6d56-4c1b-8d0a-222222222222"

    static func json(_ text: String) -> Data { Data(text.utf8) }

    static func item(_ id: String = uuidA, at: Int64 = 1_765_300_000_000, systemFields: String? = nil) -> SyncRecord {
        SyncRecord(
            kind: .item, id: id, modifiedAt: at,
            payload: json(#"{"title":"A long read","medium":"article","state":"inbox","priority":1.0,"extraction_status":"ok","url":"https://example.com/a","added_at":"2026-12-01T10:00:00Z"}"#),
            systemFields: systemFields)
    }

    static func section(_ id: String = uuidB, at: Int64 = 1_765_300_000_100) -> SyncRecord {
        SyncRecord(kind: .section, id: id, modifiedAt: at, payload: json(#"{"name":"Rust","kind":"evergreen","position":0,"is_focus":true,"colour":2}"#))
    }

    static func progress(_ id: String = uuidA, at: Int64 = 1_765_300_000_200) -> SyncRecord {
        SyncRecord(kind: .progress, id: id, modifiedAt: at, payload: json(#"{"progress":0.4,"position_hint":"page 12","last_opened_at":"2026-12-02T09:00:00Z"}"#))
    }

    static func content(_ id: String = uuidA, at: Int64 = 1_765_300_000_300, size: Int = 64) -> SyncRecord {
        let text = String(repeating: "x", count: size)
        return SyncRecord(kind: .content, id: id, modifiedAt: at, payload: json(#"{"html":"<p>\#(text)</p>","text":"\#(text)","word_count":1,"extracted_title":null}"#))
    }

    static func tombstone(_ kind: SyncKind = .item, _ id: String = uuidA, at: Int64 = 1_765_300_000_400) -> SyncRecord {
        SyncRecord(kind: kind, id: id, modifiedAt: at, deleted: true)
    }

    static func recordID(_ kind: SyncKind, _ id: String = uuidA) -> CKRecord.ID { RecordMapper().recordID(kind: kind, id: id) }

    /// A record as the server would hand it back: the mapper's record, with a change tag we can't forge, so equal to what we sent.
    static func ckRecord(_ record: SyncRecord, assets: AssetStaging = AssetStaging(directory: FileManager.default.temporaryDirectory.appending(path: "lestuds-tests-\(UUID().uuidString)"))) throws -> CKRecord {
        try RecordMapper().makeRecord(from: record, assets: assets)
    }

    static func handler(
        store: FakeSyncStore, status: StatusCollector = StatusCollector(), log: LogCollector = LogCollector(),
        hooks: SyncEventHandler.Hooks = .init(), assets: AssetStaging? = nil
    ) -> SyncEventHandler {
        SyncEventHandler(
            store: store, assets: assets ?? AssetStaging(directory: FileManager.default.temporaryDirectory.appending(path: "lestuds-tests-\(UUID().uuidString)")),
            status: status.sink, log: log.logger, hooks: hooks,
            now: { Date(timeIntervalSince1970: 1_765_400_000) }, retryDelay: .zero)
    }
}
