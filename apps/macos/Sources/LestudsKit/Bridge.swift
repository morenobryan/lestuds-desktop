// The C ABI (lestuds.h) behind a protocol. R2: Swift never blocks on Rust; `send` only
// enqueues and the push callback only copies the string and hops to the main actor.
import CLestuds
import Foundation

protocol CoreBridge: Sendable {
    func send(_ json: String)
}

/// Pushes that arrived off the main thread, waiting for the main actor.
///
/// Consecutive coalescable state pushes collapse to the latest. A push carrying effects or
/// the reader body, or a fatal, is never dropped: effects are one-shot and the body is sent
/// once, so neither can be recovered from a later state.
final class PushBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var queue: [String] = []
    private var scheduled = false

    /// Add a push. True when the caller must schedule a drain (none was pending).
    func push(_ json: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if Self.isPlainState(json), let last = queue.last, Self.isPlainState(last) {
            queue[queue.count - 1] = json
        } else {
            queue.append(json)
        }
        if scheduled { return false }
        scheduled = true
        return true
    }

    func drain() -> [String] {
        lock.lock()
        defer { lock.unlock() }
        scheduled = false
        let drained = queue
        queue.removeAll()
        return drained
    }

    /// The envelope opens `{"kind":"state","coalesce":true,` when a later state may replace
    /// this one: no effects, and no reader body that only this push carries (Rust decides).
    static let coalescablePrefix = #"{"kind":"state","coalesce":true,"#

    private static func isPlainState(_ json: String) -> Bool {
        json.hasPrefix(coalescablePrefix)
    }
}

/// Carries the buffer and the main-actor delivery into the C callback's `context`.
private final class CallbackBox: Sendable {
    let buffer = PushBuffer()
    let deliver: @MainActor @Sendable ([String]) -> Void
    init(deliver: @escaping @MainActor @Sendable ([String]) -> Void) { self.deliver = deliver }
}

private let pushCallback: lestuds_push_fn = { context, json in
    guard let context, let json else { return }
    let box = Unmanaged<CallbackBox>.fromOpaque(context).takeUnretainedValue()
    let text = String(cString: json)
    lestuds_string_free(json)
    if box.buffer.push(text) {
        Task { @MainActor in box.deliver(box.buffer.drain()) }
    }
}

/// The running Rust core.
final class RustCore: CoreBridge, @unchecked Sendable {
    private let lock = NSLock()
    private var app: OpaquePointer?
    private var box: Unmanaged<CallbackBox>?

    /// Start the core. It returns immediately; the store opens on Rust's core thread (R5).
    init?(home: String?, channel: String?, deliver: @escaping @MainActor @Sendable ([String]) -> Void) {
        let box = Unmanaged.passRetained(CallbackBox(deliver: deliver))
        guard let app = lestuds_app_start(home, channel, pushCallback, box.toOpaque()) else {
            box.release()
            return nil
        }
        self.app = app
        self.box = box
    }

    func send(_ json: String) {
        lock.lock()
        defer { lock.unlock() }
        guard let app else { return }
        lestuds_app_send(app, json)
    }

    /// Stop the core. Single permitted call into Rust that may wait; it returns without
    /// joining (F5), so the shell calls it only after `closed` or the 3 s fallback.
    func stop() {
        lock.lock()
        let app = self.app
        let box = self.box
        self.app = nil
        self.box = nil
        lock.unlock()
        guard let app else { return }
        lestuds_app_stop(app)
        box?.release()
    }

    deinit { stop() }
}
