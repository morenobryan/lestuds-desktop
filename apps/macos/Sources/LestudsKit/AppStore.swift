// The main-actor store: the latest `ViewState`, command sending, one-shot effects.
import AppKit
import Foundation
import Observation

@MainActor @Observable
final class AppStore {
    private(set) var state: ViewState?
    private(set) var fatal: String?

    /// Called once when Rust reports the final flush done (the termination reply hook).
    @ObservationIgnored var onClosed: () -> Void = {}
    /// Called when the core cannot start; the shell shows an alert and exits.
    @ObservationIgnored var onFatal: (String) -> Void = { _ in }

    @ObservationIgnored private let bridge: any CoreBridge
    @ObservationIgnored private let pasteboard: NSPasteboard
    @ObservationIgnored private let openURL: (URL) -> Void
    @ObservationIgnored private var closedReported = false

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
        bridge.send(command.json)
    }

    /// Decode pushes in arrival order and apply each; a payload that does not parse is dropped.
    func receive(_ pushes: [String]) {
        let decoder = JSONDecoder()
        for text in pushes {
            guard let push = try? decoder.decode(Push.self, from: Data(text.utf8)) else { continue }
            apply(push)
        }
    }

    func apply(_ push: Push) {
        switch push {
        case .state(let state, let effects):
            self.state = state
            for effect in effects { run(effect) }
        case .fatal(let message):
            fatal = message
            onFatal(message)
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
