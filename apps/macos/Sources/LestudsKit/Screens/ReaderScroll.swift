// Reader scroll maths and the restore state machine, kept value-typed so it is testable.
import CoreGraphics
import Foundation

struct ScrollMetrics: Equatable, Sendable {
    var offset: CGFloat
    var content: CGFloat
    var container: CGFloat

    static let zero = ScrollMetrics(offset: 0, content: 0, container: 0)

    var range: CGFloat { max(content - container, 0) }
    var scrollable: Bool { range > 1 }

    /// `offset / (content - container)` clamped to 0...1; nil when nothing scrolls or the
    /// numbers are not finite (never send NaN).
    var fraction: Double? {
        guard scrollable else { return nil }
        let value = Double(offset / range)
        guard value.isFinite else { return nil }
        return min(max(value, 0), 1)
    }
}

struct ReaderScroll: Equatable {
    enum Action: Equatable {
        case scrollTo(CGFloat)
        case report(Double)
    }

    private(set) var metrics = ScrollMetrics.zero
    private var handled: UInt64?
    private var pending: RestoreState?
    /// The offset our own restore scrolled to; its landing is not reported.
    private var restoredOffset: CGFloat?

    /// A restore request; each token is honoured once, however often it is pushed again.
    mutating func receive(_ restore: RestoreState?) {
        guard let restore, restore.token != handled else { return }
        handled = restore.token
        pending = restore
    }

    var isRestorePending: Bool { pending != nil }

    /// New geometry. A pending restore applies as soon as the content is scrollable, however
    /// late that is. Only a pure offset change (same content and container size) reports, so
    /// layout never overwrites stored progress, and keyboard (`.animating`) scrolls still do.
    /// The restore's own landing is skipped.
    mutating func update(_ metrics: ScrollMetrics) -> Action? {
        let previous = self.metrics
        self.metrics = metrics
        if let pending {
            guard metrics.scrollable else { return nil }
            self.pending = nil
            let fraction = pending.fraction.isFinite ? min(max(pending.fraction, 0), 1) : 0
            let target = CGFloat(fraction) * metrics.range
            restoredOffset = target
            return .scrollTo(target)
        }
        guard metrics.content == previous.content, metrics.container == previous.container,
            abs(metrics.offset - previous.offset) >= 0.5
        else { return nil }
        if let restored = restoredOffset {
            restoredOffset = nil
            if abs(metrics.offset - restored) < 1 { return nil }
        }
        guard let fraction = metrics.fraction else { return nil }
        return .report(fraction)
    }
}

/// At most one send per frame: remember the latest value and flush it after ~16 ms.
@MainActor
final class FrameThrottle {
    private var latest: Double?
    private var scheduled = false
    private let send: (Double) -> Void
    private let delay: Duration

    init(delay: Duration = .milliseconds(16), send: @escaping (Double) -> Void) {
        self.delay = delay
        self.send = send
    }

    func submit(_ value: Double) {
        guard value.isFinite else { return }
        latest = value
        guard !scheduled else { return }
        scheduled = true
        Task { [weak self, delay] in
            try? await Task.sleep(for: delay)
            self?.flush()
        }
    }

    /// Send the pending value now (Reader teardown, scroll settling).
    func flushNow() {
        guard let value = latest else { return }
        latest = nil
        send(value)
    }

    private func flush() {
        scheduled = false
        flushNow()
    }
}
