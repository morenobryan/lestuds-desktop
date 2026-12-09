// What the Settings screens show about sync: a pure value updated by `SyncStatusUpdate`s and an
// `@Observable` model that applies them on the main actor.
import Foundation
import Observation

/// The iCloud account as CloudKit reports it (`CKAccountStatus`), without needing a container.
public enum AccountStatus: Sendable, Equatable {
    case unknown
    case available
    case noAccount
    case restricted
    case couldNotDetermine
    case temporarilyUnavailable
}

public enum SyncPhase: Sendable, Equatable {
    /// Sync is not switched on (or the build has no container).
    case off
    case idle
    case syncing
    case error(String)
}

/// One change to the status. The coordinator and the event handler emit them in order.
public enum SyncStatusUpdate: Sendable, Equatable {
    case configured(Bool)
    case phase(SyncPhase)
    case pending(Int)
    case synced(Date)
    case account(AccountStatus)
}

/// Where status updates go. A closure, so the handler and coordinator stay free of the UI.
public struct SyncStatusSink: Sendable {
    private let deliver: @Sendable (SyncStatusUpdate) -> Void
    public init(_ deliver: @escaping @Sendable (SyncStatusUpdate) -> Void) { self.deliver = deliver }
    public func send(_ update: SyncStatusUpdate) { deliver(update) }
    public static let discard = SyncStatusSink { _ in }
}

/// The observable status for a settings screen. Hand `sink` to the coordinator; updates arrive
/// in order on the main actor.
@MainActor @Observable
public final class SyncStatusModel {
    /// False when the build names no CloudKit container: show "not set up in this build".
    public private(set) var isConfigured = false
    public private(set) var phase: SyncPhase = .off
    public private(set) var lastSynced: Date?
    public private(set) var pendingCount = 0
    public private(set) var account: AccountStatus = .unknown

    @ObservationIgnored public nonisolated let sink: SyncStatusSink
    @ObservationIgnored private var consumer: Task<Void, Never>?

    public init() {
        let (stream, continuation) = AsyncStream.makeStream(of: SyncStatusUpdate.self)
        sink = SyncStatusSink { continuation.yield($0) }
        consumer = Task { [weak self] in
            for await update in stream {
                guard let self else { return }
                self.apply(update)
            }
        }
    }

    deinit { consumer?.cancel() }

    public func apply(_ update: SyncStatusUpdate) {
        switch update {
        case .configured(let value): isConfigured = value
        case .phase(let value): phase = value
        case .pending(let value): pendingCount = value
        case .synced(let date): lastSynced = date
        case .account(let value): account = value
        }
    }

    public var isEnabled: Bool { phase != .off }
}
