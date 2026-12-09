// Ties the shared sync package to the Mac app: when to open the sync store, when to start the
// coordinator, and what the Settings section calls. Nothing here talks to CloudKit; with no
// `LestudsCloudContainer` in the Info.plist it does nothing at all (R5).
import AppKit
import Foundation
import LestudsSync
import Observation

@MainActor @Observable
final class MacSyncHost {
    let configuration: SyncConfiguration
    let model: SyncStatusModel
    /// True once the sync store is open and the coordinator exists.
    private(set) var isReady = false

    @ObservationIgnored private let openStore: @Sendable () async -> (any SyncStore)?
    @ObservationIgnored private let backend: (any SyncBackend)?
    @ObservationIgnored private var coordinator: SyncCoordinator?
    @ObservationIgnored private var driver: SyncActivityDriver?
    @ObservationIgnored private var opening = false
    @ObservationIgnored private var wantsActive = false
    @ObservationIgnored private let interval: Duration

    init(
        configuration: SyncConfiguration = SyncConfiguration(bundle: .main), model: SyncStatusModel = SyncStatusModel(),
        backend: (any SyncBackend)? = nil, interval: Duration = .seconds(10),
        openStore: @escaping @Sendable () async -> (any SyncStore)? = { await MacSyncStore.open() }
    ) {
        self.configuration = configuration
        self.model = model
        self.backend = backend
        self.interval = interval
        self.openStore = openStore
        model.apply(.configured(configuration.isConfigured))
    }

    var isConfigured: Bool { configuration.isConfigured }

    /// The app core has pushed its first state, so the database is migrated. Opens the sync
    /// store (off the main thread, with retries) and starts the coordinator. A build with no
    /// container does nothing.
    func coreDidPush() {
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
        let coordinator = SyncCoordinator(configuration: configuration, store: store, status: model.sink, backend: backend)
        self.coordinator = coordinator
        let driver = SyncActivityDriver(coordinator: coordinator, interval: interval)
        self.driver = driver
        isReady = true
        opening = false
        Task {
            await coordinator.start()
            // Activation before the coordinator was ready is picked up here.
            driver.setActive(wantsActive)
        }
    }

    /// The app became active or inactive: sync now and poll every 10 s while active.
    func setActive(_ active: Bool) {
        wantsActive = active
        driver?.setActive(active)
    }

    /// The Settings switch.
    func setEnabled(_ on: Bool) {
        guard let coordinator else { return }
        Task { on ? await coordinator.enable() : await coordinator.disable() }
    }

    func syncNow() {
        guard let coordinator else { return }
        Task { await coordinator.syncNow() }
    }
}
