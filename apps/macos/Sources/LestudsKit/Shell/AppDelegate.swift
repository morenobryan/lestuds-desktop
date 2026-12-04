// The window is built in AppKit and hosts SwiftUI: deterministic on every launch (the
// spike's WindowGroup failed to reopen for an unbundled binary) and the title bar is ours.
import AppKit
import SwiftUI

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let store: AppStore
    private let core: RustCore?
    private(set) var window: NSWindow?
    private var keyMonitor: Any?
    private var terminating = false
    private var replied = false
    private let snapshotPath: String?

    init(store: AppStore, core: RustCore?, snapshotPath: String? = nil) {
        self.store = store
        self.core = core
        self.snapshotPath = snapshotPath
        super.init()
        store.onClosed = { [weak self] in self?.finishTermination() }
        store.onFatal = { message in
            let alert = NSAlert()
            alert.alertStyle = .critical
            alert.messageText = "Lestuds could not start"
            alert.informativeText = message
            alert.runModal()
            exit(1)
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = MainMenu.build(target: self, appName: ProcessInfo.processInfo.processName)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 980, height: 720),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.title = "Lestuds"
        window.isRestorable = false
        window.minSize = NSSize(width: 760, height: 520)
        window.delegate = self
        window.contentView = NSHostingView(rootView: RootView(store: store))
        window.center()
        window.makeKeyAndOrderFront(nil)
        self.window = window
        NSApp.activate()
        installKeyMonitor()
        if core == nil { store.apply(.fatal("The core did not start.")) }
        if let snapshotPath { Snapshot.schedule(to: snapshotPath) }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    // MARK: Close (R7, F5)

    /// The close button and ⌘W quit: the core flushes before the process goes.
    func windowShouldClose(_ sender: NSWindow) -> Bool {
        NSApp.terminate(nil)
        return false
    }

    func windowDidBecomeKey(_ notification: Notification) {
        store.send(.windowActivated)
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if replied || core == nil { return .terminateNow }
        if terminating { return .terminateLater }
        terminating = true
        store.send(.windowClosing)
        // `closed` normally answers; after 3 s stop the core anyway.
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in self?.finishTermination() }
        return .terminateLater
    }

    private func finishTermination() {
        guard terminating, !replied else { return }
        replied = true
        core?.stop()
        NSApp.reply(toApplicationShouldTerminate: true)
    }

    // MARK: Menu actions send the keys Rust already routes

    @objc func openSettings() {
        store.send(.key(KeyInput(key: ",", modifiers: Modifiers(command: true))))
    }

    @objc func openSearch() {
        store.send(.key(KeyInput(key: "k", modifiers: Modifiers(command: true))))
    }

    // MARK: Keys (R8)

    private func installKeyMonitor() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            nonisolated(unsafe) let event = event
            let swallowed = MainActor.assumeIsolated { self?.route(event) ?? false }
            return swallowed ? nil : event
        }
    }

    /// True when the event is swallowed.
    private func route(_ event: NSEvent) -> Bool {
        guard let window, event.window === window, window.attachedSheet == nil else { return false }
        let responder = window.firstResponder
        if let client = responder as? NSTextInputClient, client.hasMarkedText() { return false }
        guard let name = KeyMap.name(
            keyCode: event.keyCode, characters: event.characters,
            ignoringModifiers: event.charactersIgnoringModifiers, flags: event.modifierFlags)
        else { return false }
        let flags = event.modifierFlags
        let info = KeyEventInfo(
            key: name,
            modifiers: Modifiers(
                command: flags.contains(.command), control: flags.contains(.control),
                alt: flags.contains(.option), shift: flags.contains(.shift)),
            isRepeat: event.isARepeat)
        let editing: FieldId? = responder is NSText ? (store.state?.focus ?? KeyMap.anyField) : nil
        return store.handle(key: info, editing: editing)
    }
}

/// Captures the window (including shadows) with `screencapture -l` and quits.
enum Snapshot {
    @MainActor static func schedule(to path: String) {
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) {
            guard let window = NSApp.windows.first(where: { $0.isVisible }) else { exit(1) }
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
            task.arguments = ["-x", "-o", "-l", String(window.windowNumber), path]
            try? task.run()
            task.waitUntilExit()
            exit(task.terminationStatus)
        }
    }
}
