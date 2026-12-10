import Foundation
import Testing

@testable import LestudsSync

// Regressions for the coordinator: toggling (N1), cancelling the engine (N2), account reads (S5).
/// A store whose `loadState` is slow, so an `enable()` stays suspended while the test acts.
private struct SlowStore: SyncStore {
    let inner: FakeSyncStore
    func call(_ request: SyncRequest) async throws -> SyncResponse {
        if case .loadState = request { try? await Task.sleep(for: .milliseconds(200)) }
        return try await inner.call(request)
    }
}

@Suite struct TogglingTests {
    /// N1: switching off while `enable()` is still working leaves sync off.
    @Test func offWhileTurningOnLeavesSyncOff() async throws {
        let inner = FakeSyncStore()
        let backend = SpyBackend()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.x"), store: SlowStore(inner: inner), backend: backend)
        let on = Task { await coordinator.enable() }
        try await Task.sleep(for: .milliseconds(50))
        await coordinator.disable()
        await on.value
        #expect(await !coordinator.isRunning)
        #expect(try await inner.status().enabled == false)
    }

    @Test func onOffOnEndsOn() async throws {
        let inner = FakeSyncStore()
        let backend = SpyBackend()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.x"), store: SlowStore(inner: inner), backend: backend)
        let first = Task { await coordinator.enable() }
        try await Task.sleep(for: .milliseconds(50))
        let off = Task { await coordinator.disable() }
        try await Task.sleep(for: .milliseconds(20))
        let second = Task { await coordinator.enable() }
        await first.value
        await off.value
        await second.value
        #expect(await coordinator.isRunning)
        #expect(try await inner.status().enabled)
    }
}

@Suite struct AccountStatusGatingTests {
    /// S5: while sync is off nothing asks CloudKit about the account (that builds a CKContainer).
    @Test func startWithSyncOffNeverReadsTheAccount() async {
        let backend = SpyBackend()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.x"), store: FakeSyncStore(), backend: backend)
        await coordinator.start()
        await coordinator.syncNow()
        await coordinator.refreshAccountStatus()
        #expect(backend.accountCount == 0)
        #expect(backend.makeCount == 0)
    }

    @Test func startWithSyncOnReadsTheAccount() async {
        let store = FakeSyncStore()
        store.modify { $0.status = SyncStoreStatus(enabled: true) }
        let backend = SpyBackend()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.x"), store: store, backend: backend)
        await coordinator.start()
        #expect(backend.accountCount == 1)
    }
}

@Suite struct EngineCancellationTests {
    private func running() async -> (SyncCoordinator, SpyBackend, FakeSyncStore) {
        let store = FakeSyncStore()
        store.modify { $0.status = SyncStoreStatus(enabled: true) }
        let backend = SpyBackend()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.x"), store: store, backend: backend)
        await coordinator.start()
        return (coordinator, backend, store)
    }

    /// N2: dropping an engine cancels what it is doing first.
    @Test func disableCancelsTheEngine() async {
        let (coordinator, backend, _) = await running()
        await coordinator.disable()
        #expect(backend.control.cancels == 1)
    }

    @Test func aRestartCancelsTheOldEngine() async throws {
        let (coordinator, backend, store) = await running()
        store.modify { $0.failApplyTimes = 3 }
        let handler = try #require(backend.lastHandler)
        let record = try Fixtures.ckRecord(Fixtures.item())
        await handler.handle(.fetchedRecordZoneChanges(modifications: [record], deletions: []), control: backend.control)
        for _ in 0..<200 where backend.makeCount < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(backend.makeCount == 2)
        #expect(backend.control.cancels == 1)
        #expect(await coordinator.isRunning)
    }
}

private final class Fired: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func bump() { lock.withLock { n += 1 } }
    var count: Int { lock.withLock { n } }
}

@Suite struct CoordinatorRemoteAppliedTests {
    /// S1: the hook reaches the coordinator's owner.
    @Test func appliedRowsAndASwitchOffReachTheHost() async throws {
        let store = FakeSyncStore()
        store.modify {
            $0.status = SyncStoreStatus(enabled: true)
            $0.applyReport = ApplyReport(applied: 2)
        }
        let backend = SpyBackend()
        let fired = Fired()
        let coordinator = SyncCoordinator(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.x"), store: store, backend: backend,
            remoteApplied: { fired.bump() })
        await coordinator.start()
        let handler = try #require(backend.lastHandler)
        let record = try Fixtures.ckRecord(Fixtures.item())
        await handler.handle(.fetchedRecordZoneChanges(modifications: [record], deletions: []), control: backend.control)
        #expect(fired.count == 1)
        await coordinator.disable()
        #expect(fired.count == 2)
    }
}
