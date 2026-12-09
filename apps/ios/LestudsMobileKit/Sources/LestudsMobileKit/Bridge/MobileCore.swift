import Foundation
import LestudsCommon
import LestudsMobileFFI

/// Owns the C handle to the Rust core. Every call runs on this actor's executor, off the main
/// thread, one at a time (so `close` can never overlap a call). The change callback fires on a
/// Rust worker thread; the closure given to `init` must hop to the main actor itself.
public actor MobileCore {
    private final class CallbackBox: @unchecked Sendable {
        let onChange: @Sendable () -> Void
        init(_ onChange: @escaping @Sendable () -> Void) { self.onChange = onChange }
    }

    nonisolated(unsafe) private var handle: OpaquePointer?
    nonisolated(unsafe) private var box: Unmanaged<CallbackBox>?

    public init(home: URL, onChange: @escaping @Sendable () -> Void) throws {
        let retained = Unmanaged.passRetained(CallbackBox(onChange))
        let opened = home.path.withCString { path in
            lestuds_mobile_open(path, { context in
                guard let context else { return }
                Unmanaged<CallbackBox>.fromOpaque(context).takeUnretainedValue().onChange()
            }, retained.toOpaque())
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
        handle = opened
        box = retained
    }

    /// Run one request. Failures come back as `.error`, never as a throw.
    public func send(_ request: Request) -> CoreResponse {
        guard let handle else { return .error("The library is closed.") }
        let json = request.json()
        guard let raw = lestuds_mobile_call(handle, json) else { return .error("The core did not answer.") }
        defer { lestuds_mobile_string_free(raw) }
        return CoreResponse.decode(String(cString: raw))
    }

    /// Run a request and return the raw JSON (tests and fixtures).
    public func sendRaw(_ json: String) -> String {
        guard let handle, let raw = lestuds_mobile_call(handle, json) else { return "" }
        defer { lestuds_mobile_string_free(raw) }
        return String(cString: raw)
    }

    /// Release the database. No callback runs after this returns. Safe to call twice.
    public func close() {
        if let handle {
            lestuds_mobile_close(handle)
            self.handle = nil
        }
        box?.release()
        box = nil
    }

    deinit {
        if let handle { lestuds_mobile_close(handle) }
        box?.release()
    }
}
