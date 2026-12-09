// Opt-in interaction latency log. Set LESTUDS_PERF_LOG=1 and every user command is timed from
// `AppStore.send` to the main-thread apply of the next push, and on to the moment the main run
// loop next goes idle (SwiftUI has evaluated bodies and Core Animation has committed by then).
// Lines go to stderr and to os_log (subsystem dev.lestuds.Lestuds, category perf):
//
//     lestuds-perf: key:j  send->apply 3.2 ms  (decode 1.1, apply 0.4)  apply->idle 5.9 ms  264385 B
//
// Unset, `AppStore.perf` is nil and none of this runs. Payloads are never logged: only the
// command's type, the key name for `key`, and sizes.
import CoreFoundation
import Foundation
import os

@MainActor
final class PerfProbe {
    static var isEnabled: Bool { ProcessInfo.processInfo.environment["LESTUDS_PERF_LOG"] == "1" }

    private struct Pending {
        let label: String
        let at: ContinuousClock.Instant
    }

    private let clock = ContinuousClock()
    private var pending: [Pending] = []
    private static let log = Logger(subsystem: "dev.lestuds.Lestuds", category: "perf")
    /// Where lines go; tests replace it.
    var sink: @MainActor (String) -> Void = { line in
        FileHandle.standardError.write(Data((line + "\n").utf8))
        PerfProbe.log.info("\(line, privacy: .public)")
    }

    var now: ContinuousClock.Instant { clock.now }

    /// A command is about to be sent. `json` is the encoded command; only its `type` (and the
    /// key name of a `key` command) is kept.
    func sent(_ json: String) {
        pending.append(Pending(label: Self.label(json), at: clock.now))
    }

    /// A push was decoded (between `decodeStart` and `decodeEnd`) and applied (just now).
    func applied(bytes: Int, decodeStart: ContinuousClock.Instant, decodeEnd: ContinuousClock.Instant) {
        let applied = clock.now
        let decode = Self.ms(decodeEnd - decodeStart)
        let apply = Self.ms(applied - decodeEnd)
        let labels = pending
        pending.removeAll()
        let observer = CFRunLoopObserverCreateWithHandler(
            nil, CFRunLoopActivity.beforeWaiting.rawValue, false, 3_000_000
        ) { [weak self] observer, _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                let idle = Self.ms(self.clock.now - applied)
                if labels.isEmpty {
                    self.sink(Self.line("push (no command)", total: nil, decode, apply, idle, bytes))
                }
                for label in labels {
                    let total = Self.ms(applied - label.at)
                    self.sink(Self.line(label.label, total: total, decode, apply, idle, bytes))
                }
                if let observer { CFRunLoopRemoveObserver(CFRunLoopGetMain(), observer, .commonModes) }
            }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }

    private static func line(
        _ label: String, total: Double?, _ decode: Double, _ apply: Double, _ idle: Double, _ bytes: Int
    ) -> String {
        let head = total.map { "send->apply \(fmt($0)) ms" } ?? "decode+apply"
        return "lestuds-perf: \(label)  \(head)  (decode \(fmt(decode)), apply \(fmt(apply)))"
            + "  apply->idle \(fmt(idle)) ms  \(bytes) B"
    }

    private static func fmt(_ value: Double) -> String { String(format: "%.1f", value) }

    private static func ms(_ duration: Duration) -> Double {
        let parts = duration.components
        return Double(parts.seconds) * 1000 + Double(parts.attoseconds) / 1e15
    }

    /// `{"type":"key","key":"j",…}` -> `key:j`; everything else -> its type. No payload text.
    static func label(_ json: String) -> String {
        guard let type = value(of: "type", in: json) else { return "command" }
        if type == "key", let key = value(of: "key", in: json) { return "key:\(key)" }
        return type
    }

    private static func value(of name: String, in json: String) -> String? {
        guard let start = json.range(of: "\"\(name)\":\"") else { return nil }
        let rest = json[start.upperBound...]
        guard let end = rest.firstIndex(of: "\"") else { return nil }
        return String(rest[..<end])
    }
}
