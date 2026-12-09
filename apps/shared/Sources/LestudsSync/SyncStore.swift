// The store seen from Swift: the JSON contract as typed requests and responses, and the
// protocol each app implements over its own C ABI.
import Foundation

/// One call of the contract, tagged by `call` on the wire.
public enum SyncRequest: Sendable, Equatable {
    case status
    case enable
    case disable
    case pending(limit: Int?)
    case pendingIDs
    case sent(acks: [SyncAck])
    case apply(records: [SyncRecord])
    case failed(kind: SyncKind, id: String)
    case loadState
    case saveState(String?)
    case reset
}

extension SyncRequest: Codable {
    private enum Keys: String, CodingKey { case call, limit, acks, records, kind, id, state }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .call) {
        case "status": self = .status
        case "enable": self = .enable
        case "disable": self = .disable
        case "pending": self = .pending(limit: try c.decodeIfPresent(Int.self, forKey: .limit))
        case "pending_ids": self = .pendingIDs
        case "sent": self = .sent(acks: try c.decode([SyncAck].self, forKey: .acks))
        case "apply": self = .apply(records: try c.decode([SyncRecord].self, forKey: .records))
        case "failed":
            self = .failed(
                kind: try c.decode(SyncKind.self, forKey: .kind), id: try c.decode(String.self, forKey: .id))
        case "load_state": self = .loadState
        case "save_state": self = .saveState(try c.decodeIfPresent(String.self, forKey: .state))
        case "reset": self = .reset
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .call, in: c, debugDescription: "unknown sync call \(other)")
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .status: try c.encode("status", forKey: .call)
        case .enable: try c.encode("enable", forKey: .call)
        case .disable: try c.encode("disable", forKey: .call)
        case .pending(let limit):
            try c.encode("pending", forKey: .call)
            try c.encodeIfPresent(limit, forKey: .limit)
        case .pendingIDs: try c.encode("pending_ids", forKey: .call)
        case .sent(let acks):
            try c.encode("sent", forKey: .call)
            try c.encode(acks, forKey: .acks)
        case .apply(let records):
            try c.encode("apply", forKey: .call)
            try c.encode(records, forKey: .records)
        case .failed(let kind, let id):
            try c.encode("failed", forKey: .call)
            try c.encode(kind, forKey: .kind)
            try c.encode(id, forKey: .id)
        case .loadState: try c.encode("load_state", forKey: .call)
        case .saveState(let state):
            try c.encode("save_state", forKey: .call)
            try c.encode(state, forKey: .state)
        case .reset: try c.encode("reset", forKey: .call)
        }
    }
}

/// The answer to a request, tagged by `result` on the wire.
public enum SyncResponse: Sendable, Equatable {
    case status(SyncStoreStatus)
    case ok
    case pending([SyncRecord])
    case pendingIDs([PendingID])
    case applied(ApplyReport)
    case state(String?)
}

extension SyncResponse: Codable {
    private enum Keys: String, CodingKey { case result, records, ids, state }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .result) {
        case "status": self = .status(try SyncStoreStatus(from: decoder))
        case "ok": self = .ok
        case "pending": self = .pending(try c.decode([SyncRecord].self, forKey: .records))
        case "pending_ids": self = .pendingIDs(try c.decode([PendingID].self, forKey: .ids))
        case "applied": self = .applied(try ApplyReport(from: decoder))
        case "state": self = .state(try c.decodeIfPresent(String.self, forKey: .state))
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .result, in: c, debugDescription: "unknown sync result \(other)")
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .status(let status):
            try c.encode("status", forKey: .result)
            try status.encode(to: encoder)
        case .ok: try c.encode("ok", forKey: .result)
        case .pending(let records):
            try c.encode("pending", forKey: .result)
            try c.encode(records, forKey: .records)
        case .pendingIDs(let ids):
            try c.encode("pending_ids", forKey: .result)
            try c.encode(ids, forKey: .ids)
        case .applied(let report):
            try c.encode("applied", forKey: .result)
            try report.encode(to: encoder)
        case .state(let state):
            try c.encode("state", forKey: .result)
            try c.encode(state, forKey: .state)
        }
    }
}

public enum SyncStoreError: Error, Sendable, Equatable, LocalizedError {
    /// The store answered `{"type":"error","message":…}`.
    case store(String)
    /// The store answered with a response that does not fit the request.
    case unexpectedResponse(String)
    /// The answer was not the JSON the contract describes.
    case malformed(String)
    /// There is no store to ask (not opened yet, or closed).
    case unavailable

    public var errorDescription: String? {
        switch self {
        case .store(let message): message
        case .unexpectedResponse(let what): "The store answered with something unexpected (\(what))."
        case .malformed(let what): "The store's answer could not be read (\(what))."
        case .unavailable: "The library is not open yet."
        }
    }
}

/// The store's sync API. The Mac implements it over `lestuds_sync_call`, the iPhone over
/// `{"type":"sync","request":…}` sent through `lestuds_mobile_call` (see `EnvelopeSyncStore`).
/// Implementations run the call off the main thread.
public protocol SyncStore: Sendable {
    func call(_ request: SyncRequest) async throws -> SyncResponse
}

extension SyncStore {
    public func status() async throws -> SyncStoreStatus {
        guard case .status(let status) = try await call(.status) else { throw Self.mismatch("status") }
        return status
    }

    public func enable() async throws { try await expectOK(.enable, "enable") }
    public func disable() async throws { try await expectOK(.disable, "disable") }
    public func reset() async throws { try await expectOK(.reset, "reset") }

    public func pending(limit: Int? = nil) async throws -> [SyncRecord] {
        guard case .pending(let records) = try await call(.pending(limit: limit)) else {
            throw Self.mismatch("pending")
        }
        return records
    }

    public func pendingIDs() async throws -> [PendingID] {
        guard case .pendingIDs(let ids) = try await call(.pendingIDs) else {
            throw Self.mismatch("pending_ids")
        }
        return ids
    }

    public func sent(_ acks: [SyncAck]) async throws { try await expectOK(.sent(acks: acks), "sent") }

    public func apply(_ records: [SyncRecord]) async throws -> ApplyReport {
        guard case .applied(let report) = try await call(.apply(records: records)) else {
            throw Self.mismatch("apply")
        }
        return report
    }

    public func failed(kind: SyncKind, id: String) async throws {
        try await expectOK(.failed(kind: kind, id: id), "failed")
    }

    public func loadState() async throws -> String? {
        guard case .state(let state) = try await call(.loadState) else { throw Self.mismatch("load_state") }
        return state
    }

    public func saveState(_ state: String?) async throws {
        try await expectOK(.saveState(state), "save_state")
    }

    private func expectOK(_ request: SyncRequest, _ name: String) async throws {
        guard case .ok = try await call(request) else { throw Self.mismatch(name) }
    }

    private static func mismatch(_ name: String) -> SyncStoreError { .unexpectedResponse(name) }
}

/// A `SyncStore` over a transport that sends one JSON text and returns one JSON text.
///
/// The Mac's `lestuds_sync_call` takes the bare request (`wrapsRequest: false`). The iPhone's
/// `lestuds_mobile_call` takes `{"type":"sync","request":…}` (`wrapsRequest: true`). Both
/// answer `{"type":"sync","response":…}` or `{"type":"error","message":…}`.
public struct EnvelopeSyncStore: SyncStore {
    public typealias Transport = @Sendable (String) async throws -> String

    private let wrapsRequest: Bool
    private let transport: Transport

    public init(wrapsRequest: Bool, transport: @escaping Transport) {
        self.wrapsRequest = wrapsRequest
        self.transport = transport
    }

    private struct Wrapped: Encodable {
        let type = "sync"
        let request: SyncRequest
    }

    private struct Answer: Decodable {
        let type: String
        let response: SyncResponse?
        let message: String?
    }

    public func call(_ request: SyncRequest) async throws -> SyncResponse {
        let encoder = JSONEncoder()
        let body = wrapsRequest ? try encoder.encode(Wrapped(request: request)) : try encoder.encode(request)
        let reply = try await transport(String(decoding: body, as: UTF8.self))
        let answer: Answer
        do {
            answer = try JSONDecoder().decode(Answer.self, from: Data(reply.utf8))
        } catch {
            throw SyncStoreError.malformed(String(describing: type(of: error)))
        }
        switch (answer.type, answer.response) {
        case ("sync", let response?): return response
        case ("error", _): throw SyncStoreError.store(answer.message ?? "The store reported an error.")
        default: throw SyncStoreError.malformed("type \(answer.type)")
        }
    }
}
