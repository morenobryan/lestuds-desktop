import Foundation
import Testing

@testable import LestudsSync

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func bump() { lock.withLock { n += 1 } }
    var value: Int { lock.withLock { n } }
}

@MainActor @Suite struct SyncHostTests {
    @Test func aBuildWithoutAContainerNeverOpensTheStoreOrTouchesCloudKit() async throws {
        let opened = Counter()
        let backend = SpyBackend()
        let host = SyncHost(
            configuration: SyncConfiguration(infoDictionary: ["LestudsCloudContainer": "$(LESTUDS_CLOUD_CONTAINER)"]),
            backend: backend, interval: .milliseconds(10),
            openStore: { opened.bump(); return FakeSyncStore() })
        host.storeIsReady()
        host.setActive(true)
        host.setEnabled(true)
        host.syncNow()
        host.localChangesMayExist()
        try await Task.sleep(for: .milliseconds(150))
        #expect(opened.value == 0)
        #expect(backend.makeCount == 0)
        #expect(backend.accountCount == 0)
        #expect(!host.isReady)
        #expect(!host.model.isConfigured)
        #expect(host.model.phase == .off)
    }

    /// R5: the coordinator picks CloudKit only for a configured build, so a build with no
    /// container has no backend at all, even when asked to start.
    @Test func anUnconfiguredCoordinatorHasNoBackend() async {
        let coordinator = SyncCoordinator(configuration: .unconfigured, store: FakeSyncStore())
        #expect(await coordinator.hasBackend == false)
        await coordinator.start()
        await coordinator.enable()
        await coordinator.syncNow()
        #expect(await !coordinator.isRunning)
    }

    @Test func aConfiguredBuildOpensTheStoreOnceWhenItIsReady() async throws {
        let opened = Counter()
        let host = SyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: SpyBackend(), interval: .milliseconds(10),
            openStore: { opened.bump(); return FakeSyncStore() })
        #expect(host.model.isConfigured)
        host.storeIsReady()
        host.storeIsReady()
        for _ in 0..<100 where !host.isReady { try await Task.sleep(for: .milliseconds(10)) }
        #expect(host.isReady)
        #expect(opened.value == 1)
        host.storeIsReady()
        try await Task.sleep(for: .milliseconds(30))
        #expect(opened.value == 1)
    }

    @Test func aStoreThatWillNotOpenShowsAnErrorAndCanTryAgain() async throws {
        let attempts = Counter()
        let host = SyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: SpyBackend(), interval: .milliseconds(10),
            openStore: { attempts.bump(); return nil })
        host.storeIsReady()
        for _ in 0..<100 where host.model.phase == .off { try await Task.sleep(for: .milliseconds(10)) }
        #expect(host.model.phase == .error(ICloudSyncCopy.storeUnavailable))
        #expect(!host.isReady)
        host.storeIsReady()
        for _ in 0..<100 where attempts.value < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(attempts.value == 2)
    }

    @Test func localChangesReachTheEngineOnlyWhenSyncIsOn() async throws {
        let store = FakeSyncStore()
        store.modify { $0.status = SyncStoreStatus(enabled: true) }
        let backend = SpyBackend()
        let host = SyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: backend, interval: .seconds(60), openStore: { store })
        host.storeIsReady()
        for _ in 0..<200 where backend.makeCount == 0 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(backend.makeCount == 1)
        let before = store.count("pending_ids")
        host.localChangesMayExist()
        for _ in 0..<200 where store.count("pending_ids") == before { try await Task.sleep(for: .milliseconds(10)) }
        #expect(store.count("pending_ids") > before)
    }

    /// S1: the host's hook runs on the main actor when sync applied rows or switched off.
    @Test func remoteAppliedReachesTheHostOnTheMainActor() async throws {
        let store = FakeSyncStore()
        store.modify { $0.status = SyncStoreStatus(enabled: true) }
        let backend = SpyBackend()
        let fired = Counter()
        let host = SyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: backend, interval: .seconds(60),
            remoteApplied: { MainActor.assertIsolated(); fired.bump() }, openStore: { store })
        host.storeIsReady()
        for _ in 0..<200 where backend.makeCount == 0 { try await Task.sleep(for: .milliseconds(10)) }
        host.setEnabled(false)
        for _ in 0..<200 where fired.value == 0 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(fired.value == 1)
    }

    /// N1: the switch is busy until the change has finished.
    @Test func theSwitchIsBusyWhileAToggleRuns() async throws {
        let store = FakeSyncStore()
        let backend = SpyBackend()
        let host = SyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: backend, interval: .seconds(60), openStore: { store })
        host.storeIsReady()
        for _ in 0..<200 where !host.isReady { try await Task.sleep(for: .milliseconds(10)) }
        #expect(!host.isToggling)
        host.setEnabled(true)
        #expect(host.isToggling)
        host.setEnabled(false)  // ignored while busy
        for _ in 0..<200 where host.isToggling { try await Task.sleep(for: .milliseconds(10)) }
        #expect(!host.isToggling)
        #expect(backend.makeCount == 1)
        #expect(try await store.status().enabled)
    }
}
