// One owner for "is sync running": it creates the engine only when the build names a CloudKit
// container and sync is switched on, loads and restarts it, and feeds it local changes.
//
// The apps call `start()` once the store is open, `localChangesMayExist()` after local edits
// and on a timer (see `SyncActivityDriver`), `syncNow()` on activation and from a button, and
// `enable()` / `disable()` from a switch. All of it is a no-op in a build without a container.
import CloudKit
import Foundation

public actor SyncCoordinator {
    public nonisolated let configuration: SyncConfiguration

    private let store: any SyncStore
    private let backend: (any SyncBackend)?
    private let status: SyncStatusSink
    private let log: SyncLogger
    private let assets: AssetStaging
    private let remoteApplied: @Sendable () -> Void
    private let mapper = RecordMapper()

    private var handler: SyncEventHandler?
    private var control: (any SyncEngineControl)?
    /// Start, enable, disable and restart run one at a time: each suspends while it talks to
    /// the store, and an actor lets another call run meanwhile.
    private var transitioning = false
    private var transitionWaiters: [CheckedContinuation<Void, Never>] = []

    /// - Parameters:
    ///   - backend: nil uses CloudKit for a configured build. A build with no container never
    ///     has a backend, whatever is passed, so nothing can reach CloudKit.
    ///   - remoteApplied: called (off the main thread) after sync wrote rows to the local
    ///     library, or reset or switched off. A host whose UI cannot see its own store
    ///     handle's writes refreshes here.
    public init(
        configuration: SyncConfiguration, store: any SyncStore, status: SyncStatusSink = .discard,
        backend: (any SyncBackend)? = nil, assets: AssetStaging = AssetStaging(), log: SyncLogger = .system,
        remoteApplied: @escaping @Sendable () -> Void = {}
    ) {
        self.configuration = configuration
        self.store = store
        self.status = status
        self.log = log
        self.assets = assets
        self.remoteApplied = remoteApplied
        if let id = configuration.containerIdentifier {
            self.backend = backend ?? CloudKitBackend(containerIdentifier: id)
        } else {
            self.backend = nil
        }
    }

    /// Sync is switched on and the engine is running.
    public var isRunning: Bool { control != nil }

    /// Whether a backend exists (false for a build with no container).
    var hasBackend: Bool { backend != nil }

    // MARK: Lifecycle

    /// Run `body` after every earlier transition has finished.
    private func transition(_ body: () async -> Void) async {
        if transitioning {
            await withCheckedContinuation { transitionWaiters.append($0) }
        } else {
            transitioning = true
        }
        await body()
        if transitionWaiters.isEmpty {
            transitioning = false
        } else {
            transitionWaiters.removeFirst().resume()
        }
    }

    /// Read the store's sync switch and, when on and configured, start the engine. Call it once
    /// the store is open; calling it again is harmless.
    public func start() async {
        status.send(.configured(configuration.isConfigured))
        guard backend != nil else {
            status.send(.phase(.off))
            return
        }
        await transition {
            do {
                let state = try await store.status()
                status.send(.pending(state.pending))
                if state.enabled {
                    await startEngine()
                } else {
                    status.send(.phase(.off))
                }
            } catch {
                log(.error, "reading the sync status failed: \(error.localizedDescription)")
                status.send(.phase(.error(SyncErrorText.message(for: error))))
            }
        }
        await refreshAccountStatus()
    }

    /// Switch sync on: queue every existing row, start the engine and sync.
    public func enable() async {
        guard backend != nil else { return }
        var started = false
        await transition {
            guard control == nil else { return }
            do {
                try await store.enable()
            } catch {
                status.send(.phase(.error(SyncErrorText.message(for: error))))
                return
            }
            await startEngine()
            started = control != nil
        }
        if started { await syncNow() }
    }

    /// Switch sync off: stop the engine and make the store forget everything about sync. The
    /// library on this device is untouched, and so is what is already in iCloud.
    public func disable() async {
        guard backend != nil else { return }
        await transition {
            await dropEngine()
            do {
                try await store.disable()
            } catch {
                log(.error, "switching sync off failed: \(error.localizedDescription)")
            }
            status.send(.phase(.off))
            status.send(.pending(0))
            remoteApplied()
        }
    }

    // MARK: Work

    /// Fetch and send now (the "Sync now" button, app activation).
    public func syncNow() async {
        guard let control, let handler else { return }
        await refreshAccountStatus()
        await handler.reconcile(control: control)
        do {
            try await control.fetchChanges()
            try await control.sendChanges()
        } catch {
            log(.error, "sync now failed: \(error.localizedDescription)")
            status.send(.phase(.error(SyncErrorText.message(for: error))))
        }
    }

    /// Local rows may have changed (after a command, on a timer): hand new outbox rows to the
    /// engine. Cheap when nothing changed.
    public func localChangesMayExist() async {
        guard let control, let handler else { return }
        await handler.reconcile(control: control)
    }

    /// Read the iCloud account. Does nothing while sync is off: that read builds a `CKContainer`,
    /// which a build without the iCloud entitlement must never do unasked.
    public func refreshAccountStatus() async {
        guard let backend, control != nil else { return }
        status.send(.account(await backend.accountStatus()))
    }

    // MARK: Engine

    private func startEngine() async {
        guard let backend, control == nil else { return }
        assets.purge()
        let stateText: String?
        do { stateText = try await store.loadState() } catch {
            log(.error, "loading the engine state failed: \(error.localizedDescription)")
            stateText = nil
        }
        let stateData = stateText.flatMap { Data(base64Encoded: $0) }
        let handler = SyncEventHandler(
            store: store, mapper: mapper, assets: assets, status: status, log: log,
            hooks: SyncEventHandler.Hooks(
                resyncNeeded: { [weak self] in Task { await self?.restartEngine() } },
                accountChanged: { [weak self] in Task { await self?.refreshAccountStatus() } },
                remoteApplied: remoteApplied))
        let control: any SyncEngineControl
        do {
            control = try backend.makeEngine(stateData: stateData, handler: handler)
        } catch {
            log(.error, "starting the engine failed: \(error.localizedDescription)")
            status.send(.phase(.error(SyncErrorText.message(for: error))))
            return
        }
        self.handler = handler
        self.control = control
        // A first run has no state and the zone may not exist yet. Saving an existing zone is harmless.
        if stateData == nil { control.ensureZone(mapper.zoneID) }
        status.send(.phase(.idle))
        await handler.reconcile(control: control)
    }

    /// Stop the handler, cancel what the engine is doing and forget both.
    private func dropEngine() async {
        await handler?.stop()
        let old = control
        handler = nil
        control = nil
        await old?.cancelOperations()
    }

    /// The engine's saved state can't be trusted: start it again without state.
    private func restartEngine() async {
        await transition {
            guard control != nil else { return }
            await dropEngine()
            try? await store.saveState(nil)
            await startEngine()
        }
    }
}

/// Runs "activate" when the app becomes active and "poll" every `interval` while it stays active.
/// The Mac polls every 10 seconds (design spec, "Local changes"); the iPhone does the same.
///
/// With `inactiveInterval` set it keeps polling, more slowly and without "activate", while the
/// app is inactive: on the Mac the browser extension and the CLI write through the local API
/// whether or not the app has focus. Nil (the default) stops polling when inactive.
@MainActor
public final class SyncActivityDriver {
    private let interval: Duration
    private let inactiveInterval: Duration?
    private let activate: @Sendable () async -> Void
    private let poll: @Sendable () async -> Void
    private var task: Task<Void, Never>?
    private enum Mode { case unknown, active, inactive }
    private var mode = Mode.unknown

    public init(
        interval: Duration = .seconds(10), inactiveInterval: Duration? = nil,
        activate: @escaping @Sendable () async -> Void, poll: @escaping @Sendable () async -> Void
    ) {
        self.interval = interval
        self.inactiveInterval = inactiveInterval
        self.activate = activate
        self.poll = poll
    }

    /// The usual wiring: activation syncs now, the timer polls for local changes.
    public convenience init(
        coordinator: SyncCoordinator, interval: Duration = .seconds(10), inactiveInterval: Duration? = nil
    ) {
        self.init(
            interval: interval, inactiveInterval: inactiveInterval,
            activate: { await coordinator.syncNow() },
            poll: { await coordinator.localChangesMayExist() })
    }

    /// The timer is running (active, or inactive with a slow poll).
    public var isActive: Bool { task != nil }

    /// The app became active (true) or inactive (false). Becoming active runs "activate" first.
    public func setActive(_ active: Bool) {
        guard mode != (active ? .active : .inactive) else { return }
        task?.cancel()
        task = nil
        if active {
            mode = .active
            let interval = interval
            let activate = activate
            let poll = poll
            task = Task {
                await activate()
                await Self.loop(every: interval, poll)
            }
        } else {
            mode = .inactive
            guard let slow = inactiveInterval else { return }
            let poll = poll
            task = Task { await Self.loop(every: slow, poll) }
        }
    }

    private nonisolated static func loop(every interval: Duration, _ poll: @Sendable () async -> Void) async {
        while !Task.isCancelled {
            try? await Task.sleep(for: interval)
            if Task.isCancelled { break }
            await poll()
        }
    }
}
