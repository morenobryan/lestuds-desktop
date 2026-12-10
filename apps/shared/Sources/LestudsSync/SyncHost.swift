// Ties the sync package to an app: when to open the sync store, when to start the coordinator,
// and what the Settings section calls. Both apps use it (the Mac over its own C handle, the
// iPhone over the core's `sync` request). Nothing here talks to CloudKit; with no
// `LestudsCloudContainer` in the Info.plist it does nothing at all (R5).
import Foundation
import Observation

@MainActor @Observable
public final class SyncHost {
    public let configuration: SyncConfiguration
    public let model: SyncStatusModel
    /// True once the sync store is open and the coordinator exists.
    public private(set) var isReady = false
    /// The Settings switch was flipped and the change has not finished. Disable the switch
    /// meanwhile: a second flip would queue behind this one.
    public private(set) var isToggling = false

    @ObservationIgnored private let openStore: @Sendable () async -> (any SyncStore)?
    @ObservationIgnored private let backend: (any SyncBackend)?
    @ObservationIgnored private var coordinator: SyncCoordinator?
    @ObservationIgnored private var driver: SyncActivityDriver?
    @ObservationIgnored private var opening = false
    @ObservationIgnored private var wantsActive = false
    @ObservationIgnored private let interval: Duration
    @ObservationIgnored private let inactiveInterval: Duration?
    @ObservationIgnored private let remoteApplied: @MainActor @Sendable () -> Void

    /// - Parameters:
    ///   - inactiveInterval: keep polling for local changes this often while the app is
    ///     inactive (the Mac: the local API writes whether or not the app has focus). Nil stops
    ///     polling when inactive.
    ///   - remoteApplied: called on the main actor after sync wrote rows to the local library
    ///     (or reset, or switched off). The Mac refreshes its core here, because it writes
    ///     through a second store handle the core does not watch. The iPhone's core already
    ///     reports its own writes and needs nothing.
    public init(
        configuration: SyncConfiguration = SyncConfiguration(bundle: .main), model: SyncStatusModel = SyncStatusModel(),
        backend: (any SyncBackend)? = nil, interval: Duration = .seconds(10), inactiveInterval: Duration? = nil,
        remoteApplied: @escaping @MainActor @Sendable () -> Void = {},
        openStore: @escaping @Sendable () async -> (any SyncStore)?
    ) {
        self.configuration = configuration
        self.model = model
        self.backend = backend
        self.interval = interval
        self.inactiveInterval = inactiveInterval
        self.remoteApplied = remoteApplied
        self.openStore = openStore
        model.apply(.configured(configuration.isConfigured))
    }

    public var isConfigured: Bool { configuration.isConfigured }

    /// The database is ready (the Mac's core pushed its first state; the iPhone's core opened).
    /// Opens the sync store (off the main thread, with retries) and starts the coordinator. A
    /// build with no container does nothing. Calling it again is harmless.
    public func storeIsReady() {
        guard isConfigured, coordinator == nil, !opening else { return }
        opening = true
        Task { [openStore] in
            let store = await openStore()
            guard let store else {
                opening = false
                model.apply(.phase(.error(ICloudSyncCopy.storeUnavailable)))
                return
            }
            attach(store)
        }
    }

    private func attach(_ store: any SyncStore) {
        let remoteApplied = remoteApplied
        let coordinator = SyncCoordinator(
            configuration: configuration, store: store, status: model.sink, backend: backend,
            remoteApplied: { Task { @MainActor in remoteApplied() } })
        self.coordinator = coordinator
        let driver = SyncActivityDriver(coordinator: coordinator, interval: interval, inactiveInterval: inactiveInterval)
        self.driver = driver
        isReady = true
        opening = false
        Task {
            await coordinator.start()
            // Activation before the coordinator was ready is picked up here.
            driver.setActive(wantsActive)
        }
    }

    /// The app became active or inactive: sync now and poll every 10 s while active (and every
    /// `inactiveInterval` while inactive, when set).
    public func setActive(_ active: Bool) {
        wantsActive = active
        driver?.setActive(active)
    }

    /// A local command or job may have written rows: hand them to the engine soon. Cheap.
    public func localChangesMayExist() {
        guard let coordinator else { return }
        Task { await coordinator.localChangesMayExist() }
    }

    /// The Settings switch.
    public func setEnabled(_ on: Bool) {
        guard let coordinator, !isToggling else { return }
        isToggling = true
        Task {
            if on { await coordinator.enable() } else { await coordinator.disable() }
            isToggling = false
        }
    }

    public func syncNow() {
        guard let coordinator else { return }
        Task { await coordinator.syncNow() }
    }
}
