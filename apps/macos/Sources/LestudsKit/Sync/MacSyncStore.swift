// The Mac's `SyncStore`: a second store handle (`lestuds_sync_open`) used only by the sync
// coordinator, so the app core's thread is never involved. Every call runs on its own serial
// queue (never the main thread); `lestuds_sync_close` is queued after the last call.
import CLestuds
import Foundation
import LestudsSync

/// The C handle and its queue. All access to the pointer is on `queue`.
private final class SyncHandle: @unchecked Sendable {
    private let pointer: OpaquePointer
    private let queue = DispatchQueue(label: "dev.lestuds.sync-store", qos: .utility)

    private init(_ pointer: OpaquePointer) { self.pointer = pointer }

    /// Open on a background queue. Nil when Rust returned NULL.
    static func open(home: String?) async -> SyncHandle? {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async {
                continuation.resume(returning: lestuds_sync_open(home).map(SyncHandle.init))
            }
        }
    }

    func call(_ request: String) async -> String {
        await withCheckedContinuation { continuation in
            queue.async {
                guard let answer = lestuds_sync_call(self.pointer, request) else {
                    continuation.resume(returning: #"{"type":"error","message":"sync returned nothing"}"#)
                    return
                }
                continuation.resume(returning: String(cString: answer))
                lestuds_string_free(answer)
            }
        }
    }

    deinit {
        // Queued behind any call still running. The queue holds no reference to self, only the pointer.
        nonisolated(unsafe) let pointer = pointer
        queue.async { lestuds_sync_close(pointer) }
    }
}

final class MacSyncStore: SyncStore, Sendable {
    private let handle: SyncHandle
    private let envelope: EnvelopeSyncStore

    private init(_ handle: SyncHandle) {
        self.handle = handle
        envelope = EnvelopeSyncStore(wrapsRequest: false) { [handle] json in await handle.call(json) }
    }

    /// Open the sync handle on `home` (nil: the default home), off the main thread. A first run
    /// can race the app core's migration and get NULL, so it tries again with a growing pause.
    static func open(
        home: String? = nil, attempts: Int = 6, retryDelay: Duration = .milliseconds(500)
    ) async -> MacSyncStore? {
        for attempt in 0..<attempts {
            if let handle = await SyncHandle.open(home: home) { return MacSyncStore(handle) }
            if attempt + 1 < attempts { try? await Task.sleep(for: retryDelay * (1 << attempt)) }
        }
        return nil
    }

    func call(_ request: SyncRequest) async throws -> SyncResponse {
        try await envelope.call(request)
    }
}
