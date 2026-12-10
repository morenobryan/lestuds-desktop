import Foundation
import LestudsCommon
import LestudsMobileFFI

/// Owns the C handle to the Rust core. UI calls (`send`) run on this actor's executor, off the
/// main thread, one at a time. Sync calls (`sendRawConcurrently`) take a separate path that
/// does not queue behind them, so a large first-sync apply cannot stall a screen. The Rust
/// `call` is thread-safe; a reader-writer lock keeps `close` from overlapping any call. The
/// change callback fires on a Rust worker thread; the closure given to `init` must hop to the
/// main actor itself.
public actor MobileCore {
    private final class CallbackBox: @unchecked Sendable {
        let onChange: @Sendable () -> Void
        init(_ onChange: @escaping @Sendable () -> Void) { self.onChange = onChange }
    }

    /// The handle behind a reader-writer lock: any number of calls hold it shared, `close`
    /// holds it exclusively.
    private final class Link: @unchecked Sendable {
        private let lock = UnsafeMutablePointer<pthread_rwlock_t>.allocate(capacity: 1)
        private var handle: OpaquePointer?

        init(_ handle: OpaquePointer) {
            self.handle = handle
            pthread_rwlock_init(lock, nil)
        }

        /// The response JSON, or nil once the handle is closed.
        func call(_ json: String) -> String? {
            pthread_rwlock_rdlock(lock)
            defer { pthread_rwlock_unlock(lock) }
            guard let handle else { return nil }
            guard let raw = lestuds_mobile_call(handle, json) else { return "" }
            defer { lestuds_mobile_string_free(raw) }
            return String(cString: raw)
        }

        func close() {
            pthread_rwlock_wrlock(lock)
            defer { pthread_rwlock_unlock(lock) }
            if let handle {
                lestuds_mobile_close(handle)
                self.handle = nil
            }
        }

        deinit {
            close()
            pthread_rwlock_destroy(lock)
            lock.deallocate()
        }
    }

    private nonisolated let link: Link
    nonisolated(unsafe) private var box: Unmanaged<CallbackBox>?

    /// Open the library. `home` is the app's private data folder (the database); `shared` is the
    /// App Group container (captures and the widget snapshot). This blocks while SQLite opens
    /// and migrates, so call it off the main thread.
    public init(home: URL, shared: URL, onChange: @escaping @Sendable () -> Void) throws {
        let retained = Unmanaged.passRetained(CallbackBox(onChange))
        let opened = home.path.withCString { homePath in
            shared.path.withCString { sharedPath in
                lestuds_mobile_open(homePath, sharedPath, { context in
                    guard let context else { return }
                    Unmanaged<CallbackBox>.fromOpaque(context).takeUnretainedValue().onChange()
                }, retained.toOpaque())
            }
        }
        guard let opened else {
            retained.release()
            var reason = "The library could not be opened."
            if let raw = lestuds_mobile_last_error() {
                reason = String(cString: raw)
                lestuds_mobile_string_free(raw)
            }
            throw CoreError(message: reason)
        }
        link = Link(opened)
        box = retained
    }

    /// Run one request. Failures come back as `.error`, never as a throw.
    public func send(_ request: Request) -> CoreResponse {
        guard let text = link.call(request.json()) else { return .error("The library is closed.") }
        if text.isEmpty { return .error("The core did not answer.") }
        return CoreResponse.decode(text)
    }

    /// Run a request and return the raw JSON (tests and fixtures).
    public func sendRaw(_ json: String) -> String {
        link.call(json) ?? ""
    }

    /// Run a request on a background queue instead of this actor's executor, so it does not wait
    /// behind the screens' calls and they do not wait behind it. For the sync store.
    public nonisolated func sendRawConcurrently(_ json: String) async -> String {
        await withCheckedContinuation { continuation in
            DispatchQueue.global(qos: .utility).async { [link] in
                continuation.resume(returning: link.call(json) ?? "")
            }
        }
    }

    /// Release the database. No callback runs after this returns. Safe to call twice.
    public func close() {
        link.close()
        box?.release()
        box = nil
    }

    deinit {
        link.close()
        box?.release()
    }
}
