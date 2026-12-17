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
        /// Block-anchored restore: scroll the block with this index to the top.
        case scrollToBlock(Int)
        case report(Double)
    }

    private(set) var metrics = ScrollMetrics.zero
    /// Whether the article body has loaded; set by the view from Rust's state. A placeholder
    /// or error page that fits the window is not an article that was read.
    private(set) var bodyLoaded = false
    /// Whether the fits-on-screen report has gone out for this opened item.
    private var fitReported = false
    /// Whether the body's loaded state has been set once. A body that arrives later, while
    /// the reader is open, was not laid out yet when it is announced.
    private var bodyKnown = false
    /// The content height measured while the placeholder showed; a body that loads later only
    /// counts once a fresh layout pass reports a different height.
    private var placeholderContent: CGFloat?
    private var handled: UInt64?
    private var pending: RestoreState?
    /// The offset our own restore scrolled to; its landing is not reported.
    private var restoredOffset: CGFloat?
    /// The article's blocks, weighted by text length. With one, the lazy stack's estimated
    /// height is meaningless, so progress and restore speak in blocks instead of offsets.
    private var blockMap: ReaderBlockMap?
    /// The block a restore scrolled to; reports before the scroll lands are transient.
    private var awaitingBlock: Int?
    private var bottomReported = false
    private var lastBlockFraction: Double?

    /// Block-anchored progress for an article laid out lazily. An empty map (placeholder or
    /// error page) leaves the offset-based behaviour.
    mutating func setBlockMap(_ map: ReaderBlockMap?) {
        blockMap = (map?.count ?? 0) > 0 ? map : nil
    }

    /// The topmost visible block and how far its top edge has scrolled past the viewport top
    /// (0...1). Reports progress as the weighted fraction of the article above that point.
    mutating func topBlock(index: Int, within: Double) -> Action? {
        guard let blockMap, pending == nil else { return nil }
        if let target = awaitingBlock {
            if index < target { return nil }
            awaitingBlock = nil
            if index == target { return nil }
        }
        let fraction = blockMap.progress(index: index, within: within)
        guard fraction.isFinite, fraction != lastBlockFraction else { return nil }
        lastBlockFraction = fraction
        return .report(fraction)
    }

    /// A restore request; each token is honoured once, however often it is pushed again.
    mutating func receive(_ restore: RestoreState?) {
        guard let restore, restore.token != handled else { return }
        handled = restore.token
        pending = restore
    }

    var isRestorePending: Bool { pending != nil }

    /// The body loaded (or not); a short article that already fits then reports at once.
    mutating func setBodyLoaded(_ loaded: Bool) -> Action? {
        let arrivedLate = bodyKnown && loaded && !bodyLoaded
        bodyKnown = true
        bodyLoaded = loaded
        // The current metrics belong to the placeholder: wait for the body's own layout.
        if arrivedLate {
            placeholderContent = metrics.content
            return nil
        }
        return fitReport()
    }

    /// Content that fits the container never scrolls, so no offset change will report it.
    /// Once the laid-out, loaded body fits, that is the whole article read: report 1.0, once.
    ///
    /// A restore waits for scrollable content, which a short article never has, so once the
    /// loaded body is laid out and fits there is no position to restore: the restore is dropped
    /// rather than left pending, which would otherwise block this report forever.
    private mutating func fitReport() -> Action? {
        guard bodyLoaded, !fitReported,
            metrics.content > 0, metrics.container > 0, !metrics.scrollable,
            metrics.content != placeholderContent
        else { return nil }
        placeholderContent = nil
        pending = nil
        fitReported = true
        return .report(1)
    }

    /// New geometry. A pending restore applies as soon as the content is scrollable, however
    /// late that is. Only a pure offset change (same content and container size) reports, so
    /// layout never overwrites stored progress, and keyboard (`.animating`) scrolls still do.
    /// The restore's own landing is skipped.
    mutating func update(_ metrics: ScrollMetrics) -> Action? {
        let previous = self.metrics
        self.metrics = metrics
        if let pending {
            // Content that fits never scrolls: the restore is moot, and the fit reports.
            guard metrics.scrollable else { return fitReport() }
            fitReported = true
            self.pending = nil
            let fraction = pending.fraction.isFinite ? min(max(pending.fraction, 0), 1) : 0
            if let blockMap {
                let spot = blockMap.locate(fraction: fraction)
                guard spot.index > 0 else { return nil }
                awaitingBlock = spot.index
                lastBlockFraction = blockMap.progress(index: spot.index, within: 0)
                return .scrollToBlock(spot.index)
            }
            let target = CGFloat(fraction) * metrics.range
            restoredOffset = target
            return .scrollTo(target)
        }
        if let fit = fitReport() { return fit }
        guard metrics.content == previous.content, metrics.container == previous.container,
            abs(metrics.offset - previous.offset) >= 0.5
        else { return nil }
        if let restored = restoredOffset {
            restoredOffset = nil
            if abs(metrics.offset - restored) < 1 { return nil }
        }
        if blockMap != nil {
            // Block geometry reports the rest; only the very end is read off the offset.
            let atBottom = metrics.scrollable && metrics.offset >= metrics.range - 1
            let atTop = metrics.offset <= 0
            defer { bottomReported = atBottom }
            if atTop, awaitingBlock == nil, lastBlockFraction != 0 {
                lastBlockFraction = 0
                return .report(0)
            }
            guard atBottom, !bottomReported else { return nil }
            lastBlockFraction = 1
            return .report(1)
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

/// A keyboard scroll in the Reader. The key monitor swallows every plain key for Rust's
/// controller, which has no scroll position, so the Reader's scroll keys are claimed here
/// before they are forwarded.
enum ReaderScrollStep: Equatable, Sendable {
    case line(down: Bool)
    case page(down: Bool)
    case edge(top: Bool)

    /// The key names that page or jump; outside the Reader they are left to AppKit.
    static let pagingKeys: Set<String> = ["pageup", "pagedown", "home", "end"]

    /// Points per arrow-key step.
    static let lineHeight: CGFloat = 56

    /// The step a key asks for, or nil when it is not a scroll key (or carries a modifier
    /// that gives it another meaning).
    init?(_ key: KeyEventInfo) {
        let m = key.modifiers
        guard !m.command, !m.control, !m.alt else { return nil }
        switch key.key {
        case "down": self = .line(down: true)
        case "up": self = .line(down: false)
        case "pagedown": self = .page(down: true)
        case "pageup": self = .page(down: false)
        case " ": self = .page(down: !m.shift)
        case "home": self = .edge(top: true)
        case "end": self = .edge(top: false)
        default: return nil
        }
    }

    /// Where the scroll lands: a step from the current offset, clamped to the content.
    func target(from metrics: ScrollMetrics) -> CGFloat {
        let page = max(metrics.container * 0.9, Self.lineHeight)
        let raw: CGFloat = switch self {
        case .line(let down): metrics.offset + (down ? Self.lineHeight : -Self.lineHeight)
        case .page(let down): metrics.offset + (down ? page : -page)
        case .edge(let top): top ? 0 : metrics.range
        }
        return min(max(raw, 0), metrics.range)
    }
}

/// One keyboard scroll request; the token makes two identical keys two requests.
struct ReaderScrollRequest: Equatable, Sendable {
    let step: ReaderScrollStep
    let token: UInt64
}

/// Per-block weights (text length plus a floor) and their running sums: a cheap stand-in for
/// block heights that is linear enough for progress, and known without laying anything out.
struct ReaderBlockMap: Equatable, Sendable {
    private let cumulative: [Double]  // cumulative[i] = total weight before block i; last = total

    /// Characters a block costs beyond its text (spacing, line boxes of short blocks).
    static let floor = 60.0

    init(_ blocks: [BlockState]) {
        var sums = [0.0]
        sums.reserveCapacity(blocks.count + 1)
        for block in blocks { sums.append(sums[sums.count - 1] + Self.weight(of: block)) }
        cumulative = sums
    }

    var count: Int { cumulative.count - 1 }
    private var total: Double { cumulative[cumulative.count - 1] }

    func weight(of index: Int) -> Double { cumulative[index + 1] - cumulative[index] }

    /// Fraction of the article above a point `within` (0...1) of the way through block `index`.
    func progress(index: Int, within: Double) -> Double {
        guard count > 0, total > 0 else { return 0 }
        let i = min(max(index, 0), count - 1)
        let w = within.isFinite ? min(max(within, 0), 1) : 0
        return min(max((cumulative[i] + w * weight(of: i)) / total, 0), 1)
    }

    /// The block (and position inside it) at `fraction` of the article's weight.
    func locate(fraction: Double) -> (index: Int, within: Double) {
        guard count > 0, total > 0 else { return (0, 0) }
        let f = fraction.isFinite ? min(max(fraction, 0), 1) : 0
        let target = f * total + 1e-9
        // Last block whose start is at or before the target.
        var lo = 0
        var hi = count - 1
        while lo < hi {
            let mid = (lo + hi + 1) / 2
            if cumulative[mid] <= target { lo = mid } else { hi = mid - 1 }
        }
        let w = weight(of: lo)
        return (lo, w > 0 ? min(max((target - cumulative[lo]) / w, 0), 1) : 0)
    }

    private static func weight(of block: BlockState) -> Double {
        floor + Double(textLength(block))
    }

    private static func textLength(_ block: BlockState) -> Int {
        switch block {
        case .paragraph(let inlines): inlineLength(inlines)
        case .heading(_, let children): inlineLength(children) * 2
        case .list(_, let items): items.reduce(0) { $0 + $1.reduce(0) { $0 + textLength($1) + Int(floor) } }
        case .blockquote(let inner): inner.reduce(0) { $0 + textLength($1) }
        case .codeBlock(_, let text): text.utf8.count
        case .image(_, let alt, _, _): alt.utf8.count + 200
        case .table(let rows):
            rows.reduce(0) { $0 + $1.cells.reduce(0) { $0 + inlineLength($1) } + Int(floor) }
        case .rule: 0
        }
    }

    private static func inlineLength(_ inlines: [InlineState]) -> Int {
        inlines.reduce(0) { sum, inline in
            switch inline {
            case .text(let v), .code(let v): sum + v.utf8.count
            case .emphasis(let c), .strong(let c), .link(let c, _): sum + inlineLength(c)
            case .image(_, let alt): sum + alt.utf8.count
            }
        }
    }
}
