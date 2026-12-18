// The main-actor store: the latest `ViewState`, command sending, one-shot effects.
import AppKit
import Foundation
import LestudsSync
import Observation
import os

@MainActor @Observable
final class AppStore {
    private(set) var state: ViewState?
    private(set) var fatal: String?
    /// Pushes and commands that failed to decode or encode. Visible so a stalled UI or
    /// quit can be told apart from a quiet core.
    private(set) var droppedPushes = 0
    private(set) var droppedCommands = 0
    /// The newest keyboard scroll the Reader should perform.
    private(set) var readerScroll: ReaderScrollRequest?
    @ObservationIgnored private var readerScrollToken: UInt64 = 0

    /// Called once when Rust reports the final flush done (the termination reply hook).
    @ObservationIgnored var onClosed: () -> Void = {}
    /// Called when the core cannot start; the shell shows an alert and exits.
    @ObservationIgnored var onFatal: (String) -> Void = { _ in }
    /// Called with the reason (never the payload) whenever a push or command is dropped.
    @ObservationIgnored var onDrop: (String) -> Void = { _ in }
    /// Called with each push that decoded, just before it is applied.
    @ObservationIgnored var onPush: (Push) -> Void = { _ in }
    private static let log = Logger(subsystem: "dev.lestuds.Lestuds", category: "bridge")

    /// The Mac's iCloud sync host (nil in tests). It starts after the first push.
    @ObservationIgnored var sync: SyncHost?
    @ObservationIgnored private var firstPushSeen = false
    /// A command went to the core and no push has followed it yet.
    @ObservationIgnored private var commandAwaitsPush = false
    /// How long after a push (or a remote write) the store waits before nudging sync or the
    /// core, so a burst becomes one call.
    @ObservationIgnored var syncDelay: Duration = .milliseconds(400)
    @ObservationIgnored private var nudgeTask: Task<Void, Never>?
    @ObservationIgnored private var remoteRefreshTask: Task<Void, Never>?

    /// Opt-in latency log (LESTUDS_PERF_LOG=1); nil, and free, otherwise.
    @ObservationIgnored var perf: PerfProbe? = PerfProbe.isEnabled ? PerfProbe() : nil

    @ObservationIgnored private let bridge: any CoreBridge
    @ObservationIgnored private let pasteboard: NSPasteboard
    @ObservationIgnored private let openURL: (URL) -> Void
    @ObservationIgnored private var closedReported = false
    /// The last reader body Rust sent, with its document key. Later reader pushes for the
    /// same key omit the blocks and are filled in from here.
    @ObservationIgnored private var readerBody: (key: String, blocks: BlockList)?
    /// The list rows Rust sent last. Later frames for the same key omit them.
    @ObservationIgnored private var heldRows = HeldRows()

    init(
        bridge: any CoreBridge,
        pasteboard: NSPasteboard = .general,
        openURL: @escaping (URL) -> Void = { NSWorkspace.shared.open($0) }
    ) {
        self.bridge = bridge
        self.pasteboard = pasteboard
        self.openURL = openURL
    }

    func send(_ command: Command) {
        do {
            let json = try command.encoded()
            perf?.sent(json)
            bridge.send(json)
            commandAwaitsPush = true
        } catch {
            droppedCommands += 1
            report("command dropped: \(Self.reason(error))")
        }
    }

    /// R6: never log a payload; only what kind of failure it was.
    private func report(_ reason: String) {
        Self.log.error("\(reason, privacy: .public)")
        onDrop(reason)
    }

    private static func reason(_ error: any Error) -> String {
        switch error {
        case let error as DecodingError:
            switch error {
            case .typeMismatch: "type mismatch"
            case .valueNotFound: "value not found"
            case .keyNotFound: "key not found"
            case .dataCorrupted: "data corrupted"
            @unknown default: "decoding error"
            }
        case is EncodingError: "encoding error"
        default: String(describing: type(of: error))
        }
    }

    private let decoder = JSONDecoder()

    /// Decode pushes in arrival order and apply each; a payload that does not parse is dropped.
    func receive(_ pushes: [String]) {
        for text in pushes {
            do {
                let decodeStart = perf?.now
                let push = try decoder.decode(Push.self, from: Data(text.utf8))
                let decodeEnd = perf?.now
                onPush(push)
                apply(push)
                if let perf, let decodeStart, let decodeEnd {
                    perf.applied(bytes: text.utf8.count, decodeStart: decodeStart, decodeEnd: decodeEnd)
                }
            } catch {
                droppedPushes += 1
                report("push dropped: \(Self.reason(error))")
            }
        }
        if commandAwaitsPush {
            commandAwaitsPush = false
            nudgeSync()
        }
    }

    /// A command's result has reached the screen, so the rows it wrote are in the outbox: hand
    /// them to the sync engine now instead of at the next poll (S4). One call per burst.
    private func nudgeSync() {
        guard let sync else { return }
        nudgeTask?.cancel()
        let delay = syncDelay
        nudgeTask = Task {
            try? await Task.sleep(for: delay)
            if !Task.isCancelled { sync.localChangesMayExist() }
        }
    }

    /// Sync wrote rows through its own store handle, which the core's change inbox does not
    /// see: ask the core to read them (S1). One refresh per burst.
    func remoteChangesApplied() {
        guard remoteRefreshTask == nil else { return }
        let delay = syncDelay
        remoteRefreshTask = Task {
            try? await Task.sleep(for: delay)
            remoteRefreshTask = nil
            send(.refresh)
        }
    }

    func apply(_ push: Push) {
        switch push {
        case .state(var state, let effects):
            resolveBody(&state)
            for problem in heldRows.resolve(&state) { report(problem) }
            self.state = state
            for effect in effects { run(effect) }
            if !firstPushSeen {
                // The core has migrated the database: a second handle can open now.
                firstPushSeen = true
                sync?.storeIsReady()
            }
        case .fatal(let message):
            fatal = message
            onFatal(message)
        }
    }

    /// Remember a pushed reader body, or fill in one the push left out.
    private func resolveBody(_ state: inout ViewState) {
        guard let reader = state.reader else {
            readerBody = nil
            return
        }
        if !reader.blocks.omitted {
            readerBody = (reader.documentKey, reader.blocks)
        } else if let body = readerBody, body.key == reader.documentKey {
            state.reader?.blocks = body.blocks
        } else {
            report("reader body missing for its document key")
        }
    }

    private func run(_ effect: Effect) {
        switch effect {
        case .copyText(let text):
            pasteboard.clearContents()
            pasteboard.setString(text, forType: .string)
        case .openUrl(let url):
            if let url = URL(string: url) { openURL(url) }
        case .closed:
            guard !closedReported else { return }
            closedReported = true
            onClosed()
        }
    }

    /// Route one key from the shell's monitor. True when the key is swallowed.
    /// F4: outside a field ⌘V reads the pasteboard and sends `paste`; in a field the
    /// native paste applies.
    func handle(key: KeyEventInfo, editing: FieldId?) -> Bool {
        // The Reader's scroll keys. A selectable-text responder is not one of Rust's fields
        // (`focus` is nil), so it does not count as editing here.
        // An overlay (pairing prompt, shortcut sheet, palette) owns the keys while it is up.
        if let step = ReaderScrollStep(key), state?.view == .reader, state?.reader != nil,
            state?.pairing == nil, state?.shortcuts == nil, state?.palette == nil,
            editing == nil || state?.focus == nil
        {
            readerScrollToken += 1
            readerScroll = ReaderScrollRequest(step: step, token: readerScrollToken)
            return true
        }
        guard KeyMap.forward(key, editing: editing) else { return false }
        if editing == nil, key.modifiers.command, key.key == "v" {
            if let text = pasteboard.string(forType: .string), !text.isEmpty {
                send(.paste(text))
            }
            return true
        }
        send(.key(KeyInput(key: key.key, modifiers: key.modifiers, isRepeat: key.isRepeat)))
        return true
    }
}
