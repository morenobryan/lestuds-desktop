// The entry point `main.swift` calls: wire the core, the store and the window together.
import AppKit
import CLestuds
import LestudsSync

public enum LestudsApp {
    /// Register the bundled fonts; the number registered (9 expected).
    public static func registerFonts() -> Int { Fonts.register() }

    /// Run the app. `appearance` is the `--light`/`--dark` override; `snapshot` the
    /// capture-and-quit path. Never returns.
    @MainActor
    public static func run(dark: Bool?, snapshot: String?) -> Never {
        Fonts.register()
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        if let dark { app.appearance = NSAppearance(named: dark ? .darkAqua : .aqua) }

        let channel = Bundle.main.object(forInfoDictionaryKey: "LestudsChannel") as? String
        let relay = Relay()
        // The callback may arrive (even synchronously) before the store exists: the relay
        // holds nothing until `store` is set, and every push is delivered on the main actor.
        let core = RustCore(home: nil, channel: channel) { pushes in relay.store?.receive(pushes) }
        let store = AppStore(bridge: core ?? NullBridge())
        // Sync is a no-op unless the Info.plist names a CloudKit container (R5).
        // Rows sync writes reach the core only through `remoteApplied`, and local rows written
        // while the app is inactive (browser captures through the local API) wait for the
        // slow poll.
        store.sync = SyncHost(
            inactiveInterval: .seconds(60),
            remoteApplied: { [weak store] in store?.remoteChangesApplied() },
            openStore: { await MacSyncStore.open() })
        relay.store = store
        if PerfDriver.isEnabled { PerfDriver(store).start() }
        let delegate = AppDelegate(store: store, core: core, snapshotPath: snapshot)
        app.delegate = delegate
        app.run()
        exit(0)
    }
}

@MainActor private final class Relay {
    var store: AppStore?
}

private struct NullBridge: CoreBridge {
    func send(_ json: String) {}
}
