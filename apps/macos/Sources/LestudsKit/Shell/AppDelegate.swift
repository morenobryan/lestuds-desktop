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
    private var mouseMonitor: Any?
    private var scrollSwipe = KeyMap.ScrollSwipe.idle
    private var gate = TerminationGate()
    private let snapshotPath: String?

    init(store: AppStore, core: RustCore?, snapshotPath: String? = nil) {
        self.store = store
        self.core = core
        self.snapshotPath = snapshotPath
        super.init()
        store.onClosed = { [weak self] in self?.finish(self?.gate.closed() ?? .nothing) }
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
        NSApp.mainMenu = MainMenu.build(target: self, appName: AppIdentity.current)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 980, height: 720),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.title = AppIdentity.current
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
        let (reply, begin) = gate.requested(hasCore: core != nil)
        guard begin else { return reply == .terminateNow ? .terminateNow : .terminateLater }
        store.send(.windowClosing)
        // `closed` normally answers. After 3 s reply anyway, without `core.stop()`: it blocks
        // while the core thread is stuck, and the process exits regardless (amended F5/R7).
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
            self?.finish(self?.gate.timedOut() ?? .nothing)
        }
        return .terminateLater
    }

    private func finish(_ action: TerminationGate.Finish) {
        switch action {
        case .nothing: return
        case .stopCoreThenReply: core?.stop()
        case .replyOnly: break
        }
        NSApp.reply(toApplicationShouldTerminate: true)
    }

    // MARK: Menu actions send the keys Rust already routes

    @objc func openSettings() {
        store.send(.key(KeyInput(key: ",", modifiers: Modifiers(command: true))))
    }

    @objc func openShortcuts() {
        store.send(.toggleShortcuts)
    }

    @objc func openBenchGuide() {
        store.send(.showBenchGuide)
    }

    @objc func goToBench() { store.send(.navigate(.bench)) }
    @objc func goToInbox() { store.send(.navigate(.inbox)) }
    @objc func goToLibrary() { store.send(.navigate(.library)) }
    @objc func goToReview() { store.send(.navigate(.review)) }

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
        // The mouse's back button and page swipes go back like ⌘←, even with a text field
        // focused. Logi Options+ sends its Back button as a swipe.
        mouseMonitor = NSEvent.addLocalMonitorForEvents(
            matching: [.otherMouseDown, .swipe, .scrollWheel]
        ) {
            [weak self] event in
            nonisolated(unsafe) let event = event
            let swallowed = MainActor.assumeIsolated { self?.routeMouse(event) ?? false }
            return swallowed ? nil : event
        }
    }

    /// True when the event is swallowed.
    private func routeMouse(_ event: NSEvent) -> Bool {
        guard let window, event.window === window, window.attachedSheet == nil else { return false }
        switch event.type {
        case .otherMouseDown:
            guard KeyMap.isBackButton(event.buttonNumber) else { return false }
        case .swipe:
            guard KeyMap.isSwipeBack(deltaX: event.deltaX) else { return false }
        case .scrollWheel:
            trackScrollSwipe(event)
            return false
        default:
            return false
        }
        store.goBack()
        return true
    }

    /// The two-finger page swipe, when System Settings turns it on: a horizontal scroll
    /// that starts on the reader or an item screen is tracked as a swipe; right goes back.
    private func trackScrollSwipe(_ event: NSEvent) {
        let previous = scrollSwipe
        scrollSwipe = previous.next(
            began: event.phase == .began, ended: event.phase == .ended || event.phase == .cancelled,
            deltaX: event.scrollingDeltaX, deltaY: event.scrollingDeltaY)
        guard scrollSwipe == .horizontal, previous != .horizontal, event.phase != [],
            NSEvent.isSwipeTrackingFromScrollEventsEnabled, store.canGoBack
        else { return }
        event.trackSwipeEvent(
            options: [.lockDirection, .clampGestureAmount], dampenAmountThresholdMin: 0, max: 1
        ) { [weak self] amount, _, isComplete, _ in
            guard isComplete, amount > 0 else { return }
            MainActor.assumeIsolated { self?.store.goBack() }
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
        return store.handle(key: KeyMap.alias(info, editing: editing), editing: editing)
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
