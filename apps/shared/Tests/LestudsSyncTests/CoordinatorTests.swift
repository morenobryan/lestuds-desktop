import CloudKit
import Foundation
import Testing

@testable import LestudsSync

@Suite struct ConfigurationTests {
    @Test(arguments: [nil, "", "   ", "$(LESTUDS_CLOUD_CONTAINER)", "$(X)", " $(X) "])
    func missingEmptyOrUnexpandedMeansNoContainer(value: String?) {
        let config = SyncConfiguration(containerIdentifier: value)
        #expect(!config.isConfigured)
        #expect(config.containerIdentifier == nil)
    }

    @Test func aRealIdentifierIsKeptTrimmed() {
        let config = SyncConfiguration(containerIdentifier: "  iCloud.dev.lestuds \n")
        #expect(config.isConfigured)
        #expect(config.containerIdentifier == "iCloud.dev.lestuds")
    }

    @Test func itReadsTheInfoPlistKey() {
        #expect(SyncConfiguration.infoPlistKey == "LestudsCloudContainer")
        #expect(SyncConfiguration(infoDictionary: ["LestudsCloudContainer": "iCloud.dev.lestuds"]).isConfigured)
        #expect(!SyncConfiguration(infoDictionary: ["LestudsCloudContainer": ""]).isConfigured)
        #expect(!SyncConfiguration(infoDictionary: ["Other": "x"]).isConfigured)
        #expect(!SyncConfiguration(infoDictionary: nil).isConfigured)
        // The test process has no such key.
        #expect(!SyncConfiguration(bundle: .main).isConfigured)
    }
}

/// R5: a build without a container never reaches CloudKit.
@Suite struct GatingTests {
    @Test func anUnconfiguredCoordinatorNeverTouchesTheBackendOrTheStore() async {
        let store = FakeSyncStore()
        let backend = SpyBackend()
        let status = StatusCollector()
        let coordinator = SyncCoordinator(configuration: .unconfigured, store: store, status: status.sink, backend: backend)

        await coordinator.start()
        await coordinator.enable()
        await coordinator.syncNow()
        await coordinator.localChangesMayExist()
        await coordinator.refreshAccountStatus()
        await coordinator.disable()

        #expect(backend.makeCount == 0)
        #expect(backend.accountCount == 0)
        #expect(store.requests.isEmpty)
        #expect(await !coordinator.isRunning)
        #expect(await !coordinator.hasBackend)
        #expect(status.updates.first == .configured(false))
    }

    @Test func aDefaultCoordinatorForAnUnconfiguredBuildHasNoBackendAtAll() async {
        let coordinator = SyncCoordinator(configuration: SyncConfiguration(infoDictionary: ["LestudsCloudContainer": "$(LESTUDS_CLOUD_CONTAINER)"]), store: FakeSyncStore())
        #expect(await !coordinator.hasBackend)
        await coordinator.start()
        await coordinator.enable()
        #expect(await !coordinator.isRunning)
    }

    @Test func aConfiguredCoordinatorGetsTheCloudKitBackendWithoutCreatingAContainer() async {
        // Constructing the backend must not touch CKContainer (it would crash without the entitlement).
        let coordinator = SyncCoordinator(configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"), store: FakeSyncStore())
        #expect(await coordinator.hasBackend)
        #expect(await !coordinator.isRunning)
    }

    @Test func theRealBackendRefusesBeforeCloudKitWhenTheSignatureLacksTheContainer() async {
        // The test binary carries no iCloud entitlement, so asking for an engine must throw
        // instead of crashing inside CKContainer(identifier:).
        let backend = CloudKitBackend(containerIdentifier: "iCloud.dev.lestuds")
        let handler = Fixtures.handler(store: FakeSyncStore())
        #expect(throws: SyncSetupError.notEntitled("iCloud.dev.lestuds")) {
            _ = try backend.makeEngine(stateData: nil, handler: handler)
        }
        #expect(await backend.accountStatus() == .unknown)
    }

    @Test func aBuildThatIsConfiguredButNotSignedShowsAnErrorAndStaysOffline() async {
        let store = FakeSyncStore()
        store.modify { $0.status.enabled = true }
        let status = StatusCollector()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"), store: store, status: status.sink,
            backend: CloudKitBackend(containerIdentifier: "iCloud.dev.lestuds"))
        await coordinator.start()
        #expect(await !coordinator.isRunning)
        #expect(status.updates.contains(.phase(.error("This build is not signed for iCloud."))))
    }
}

@Suite struct CoordinatorTests {
    private func make(
        enabled: Bool = false, state: String? = nil, backend: SpyBackend = SpyBackend()
    ) -> (SyncCoordinator, FakeSyncStore, SpyBackend, StatusCollector) {
        let store = FakeSyncStore()
        store.modify { $0.status.enabled = enabled; $0.savedState = state }
        let status = StatusCollector()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"), store: store, status: status.sink,
            backend: backend)
        return (coordinator, store, backend, status)
    }

    @Test func startWithSyncOffCreatesNoEngine() async {
        let (coordinator, _, backend, status) = make(enabled: false)
        await coordinator.start()
        #expect(backend.makeCount == 0)
        #expect(await !coordinator.isRunning)
        #expect(status.updates.contains(.configured(true)))
        #expect(status.updates.contains(.phase(.off)))
        // The account is read only while sync is on (S5): that read builds a CKContainer.
        #expect(!status.updates.contains(.account(.available)))
    }

    @Test func startWithSyncOnCreatesTheEngineWithTheSavedStateAndQueuesLocalChanges() async {
        let saved = Data("saved-engine-state".utf8)
        let (coordinator, store, backend, status) = make(enabled: true, state: saved.base64EncodedString())
        store.modify { $0.pending = [Fixtures.item()] }
        await coordinator.start()

        #expect(backend.makeCount == 1)
        #expect(backend.lastState == .some(saved))
        #expect(await coordinator.isRunning)
        // With a saved state the zone is known to exist.
        #expect(backend.control.zoneSaves.isEmpty)
        #expect(backend.control.pendingChanges == [.save(Fixtures.recordID(.item))])
        #expect(status.updates.contains(.phase(.idle)))
    }

    @Test func aFirstRunWithoutStateCreatesTheZone() async {
        let (coordinator, _, backend, _) = make(enabled: true, state: nil)
        await coordinator.start()
        #expect(backend.lastState == .some(nil))
        #expect(backend.control.zoneSaves == [Fixtures.zone])
    }

    @Test func enableTurnsSyncOnInTheStoreStartsTheEngineAndSyncs() async {
        let (coordinator, store, backend, _) = make(enabled: false)
        await coordinator.enable()
        #expect(store.count("enable") == 1)
        #expect(backend.makeCount == 1)
        #expect(backend.control.fetches == 1)
        #expect(backend.control.sends == 1)
        #expect(await coordinator.isRunning)
        // A second enable does not make a second engine.
        await coordinator.enable()
        #expect(backend.makeCount == 1)
    }

    @Test func disableStopsTheEngineAndClearsTheStore() async {
        let (coordinator, store, backend, status) = make(enabled: true)
        await coordinator.start()
        await coordinator.disable()
        #expect(await !coordinator.isRunning)
        #expect(store.count("disable") == 1)
        #expect(status.updates.suffix(2) == [.phase(.off), .pending(0)])
        // The old handler ignores late events.
        let handler = backend.lastHandler
        await handler?.handle(.stateUpdate(Data("late".utf8)), control: FakeControl())
        #expect(store.read { $0.savedState } == nil)
        // Later calls do nothing.
        await coordinator.syncNow()
        #expect(backend.control.fetches == 0)
    }

    @Test func syncNowFetchesAndSendsAndPicksUpLocalChanges() async {
        let (coordinator, store, backend, _) = make(enabled: true, state: Data("s".utf8).base64EncodedString())
        await coordinator.start()
        store.modify { $0.pending = [Fixtures.section()] }
        await coordinator.syncNow()
        #expect(backend.control.fetches == 1)
        #expect(backend.control.sends == 1)
        #expect(backend.control.pendingChanges == [.save(Fixtures.recordID(.section, Fixtures.uuidB))])
    }

    @Test func aFailingSyncNowShowsAnError() async {
        let (coordinator, _, backend, status) = make(enabled: true)
        backend.control.fetchError = CKError(.notAuthenticated)
        await coordinator.start()
        await coordinator.syncNow()
        #expect(status.updates.contains(.phase(.error("Sign in to iCloud to sync."))))
        #expect(backend.control.sends == 0)
    }

    @Test func localChangesMayExistPollsOnlyNewRows() async {
        let (coordinator, store, backend, _) = make(enabled: true, state: Data("s".utf8).base64EncodedString())
        await coordinator.start()
        #expect(backend.control.pendingChanges.isEmpty)
        store.modify { $0.pending = [Fixtures.item()] }
        await coordinator.localChangesMayExist()
        await coordinator.localChangesMayExist()
        #expect(backend.control.pendingChanges == [.save(Fixtures.recordID(.item))])
    }

    @Test func aStateTheStoreCouldNotKeepRestartsTheEngineWithoutState() async throws {
        let saved = Data("s".utf8).base64EncodedString()
        let (coordinator, store, backend, _) = make(enabled: true, state: saved)
        await coordinator.start()
        let handler = try #require(backend.lastHandler)
        store.modify { $0.failApplyTimes = 99 }
        await handler.handle(
            .fetchedRecordZoneChanges(modifications: [try Fixtures.ckRecord(Fixtures.item())], deletions: []), control: backend.control)

        // The resync hook restarts on its own task.
        for _ in 0..<100 where backend.makeCount < 2 { try await Task.sleep(for: .milliseconds(20)) }
        #expect(backend.makeCount == 2)
        #expect(backend.lastState == .some(nil))
        #expect(store.read { $0.savedState } == nil)
    }

    @Test func anEngineThatCannotStartLeavesSyncOffWithAnError() async {
        let backend = SpyBackend()
        backend.makeError = SyncSetupError.notEntitled("iCloud.dev.lestuds")
        let (coordinator, _, _, status) = make(enabled: true, backend: backend)
        await coordinator.start()
        #expect(await !coordinator.isRunning)
        #expect(status.updates.contains(.phase(.error("This build is not signed for iCloud."))))
    }

    @Test func aStoreThatCannotAnswerStatusShowsAnError() async {
        let (coordinator, store, backend, status) = make(enabled: true)
        store.modify { $0.failingCalls = ["status"] }
        await coordinator.start()
        #expect(backend.makeCount == 0)
        #expect(status.updates.contains(.phase(.error("boom"))))
    }
}

@Suite struct StatusModelTests {
    @MainActor @Test func applyingUpdatesChangesTheModel() {
        let model = SyncStatusModel()
        #expect(model.phase == .off)
        #expect(!model.isConfigured)
        #expect(!model.isEnabled)
        let date = Date(timeIntervalSince1970: 100)
        for update: SyncStatusUpdate in [.configured(true), .phase(.syncing), .pending(4), .synced(date), .account(.noAccount)] {
            model.apply(update)
        }
        #expect(model.isConfigured)
        #expect(model.phase == .syncing)
        #expect(model.isEnabled)
        #expect(model.pendingCount == 4)
        #expect(model.lastSynced == date)
        #expect(model.account == .noAccount)
    }

    @MainActor @Test func theSinkDeliversInOrderOnTheMainActor() async throws {
        let model = SyncStatusModel()
        for count in 1...50 { model.sink.send(.pending(count)) }
        model.sink.send(.phase(.error("x")))
        for _ in 0..<100 where model.phase != .error("x") { try await Task.sleep(for: .milliseconds(10)) }
        #expect(model.pendingCount == 50)
        #expect(model.phase == .error("x"))
    }
}

@Suite struct ActivityDriverTests {
    final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var a = 0
        private var p = 0
        func activated() { lock.withLock { a += 1 } }
        func polled() { lock.withLock { p += 1 } }
        var activations: Int { lock.withLock { a } }
        var polls: Int { lock.withLock { p } }
    }

    @MainActor @Test func activatingRunsActivateThenPollsUntilDeactivated() async throws {
        let counter = Counter()
        let driver = SyncActivityDriver(interval: .milliseconds(20), activate: { counter.activated() }, poll: { counter.polled() })
        #expect(!driver.isActive)
        driver.setActive(true)
        driver.setActive(true)
        #expect(driver.isActive)
        for _ in 0..<200 where counter.polls < 3 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(counter.activations == 1)
        #expect(counter.polls >= 3)

        driver.setActive(false)
        #expect(!driver.isActive)
        try await Task.sleep(for: .milliseconds(60))
        let settled = counter.polls
        try await Task.sleep(for: .milliseconds(100))
        #expect(counter.polls == settled)

        driver.setActive(true)
        for _ in 0..<200 where counter.activations < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(counter.activations == 2)
        driver.setActive(false)
    }

    /// S4: with an inactive interval the timer keeps going, slowly and without "activate".
    @MainActor @Test func anInactiveIntervalKeepsPollingSlowlyWithoutActivating() async throws {
        let counter = Counter()
        let driver = SyncActivityDriver(
            interval: .milliseconds(10), inactiveInterval: .milliseconds(80),
            activate: { counter.activated() }, poll: { counter.polled() })
        driver.setActive(true)
        for _ in 0..<200 where counter.polls < 5 { try await Task.sleep(for: .milliseconds(10)) }
        driver.setActive(false)
        #expect(driver.isActive)
        try await Task.sleep(for: .milliseconds(30))
        let before = counter.polls
        try await Task.sleep(for: .milliseconds(500))
        let slow = counter.polls - before
        #expect(slow >= 2)
        #expect(slow <= 9)
        #expect(counter.activations == 1)
        driver.setActive(true)
        for _ in 0..<200 where counter.activations < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(counter.activations == 2)
        driver.setActive(false)
    }
}
