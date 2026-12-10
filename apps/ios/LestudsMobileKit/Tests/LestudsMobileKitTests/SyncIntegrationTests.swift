import CloudKit
import Foundation
import LestudsCommon
import LestudsSync
import Testing
@testable import LestudsMobileKit

private final class Tally: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    func bump() { lock.withLock { count += 1 } }
    var value: Int { lock.withLock { count } }
}

/// An engine that only remembers what it was asked to send.
private final class RecordingControl: SyncEngineControl, @unchecked Sendable {
    private let lock = NSLock()
    private var pending: [PendingChange] = []
    var pendingChanges: [PendingChange] { lock.withLock { pending } }
    func add(_ changes: [PendingChange]) { lock.withLock { for c in changes where !pending.contains(c) { pending.append(c) } } }
    func remove(_ changes: [PendingChange]) { lock.withLock { pending.removeAll { changes.contains($0) } } }
    func ensureZone(_ zoneID: CKRecordZone.ID) {}
    func fetchChanges() async throws {}
    func sendChanges() async throws {}
}

/// A backend with no CloudKit behind it. It counts how often it is asked for anything.
private final class FakeBackend: SyncBackend, @unchecked Sendable {
    let asked = Tally()
    let control = RecordingControl()
    func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl {
        asked.bump()
        return control
    }

    func accountStatus() async -> AccountStatus {
        asked.bump()
        return .available
    }
}

/// The sync wiring against the real Rust core on a temporary home.
@MainActor @Suite struct SyncIntegrationTests {
    private func home() -> URL {
        FileManager.default.temporaryDirectory.appending(path: "lestuds-sync-\(UUID().uuidString)", directoryHint: .isDirectory)
    }

    private func wait(_ what: String, _ ready: () -> Bool) async throws {
        for _ in 0..<200 where !ready() { try await Task.sleep(for: .milliseconds(25)) }
        #expect(ready(), "timed out waiting for \(what)")
    }

    /// R5: a build with no container never reaches CloudKit, whatever else is wired.
    @Test func anUnconfiguredBuildNeverTouchesTheBackend() async throws {
        let home = home()
        defer { try? FileManager.default.removeItem(at: home) }
        let backend = FakeBackend()
        let model = AppModel(home: home, shared: home.appending(path: "shared"), syncConfiguration: .unconfigured, syncBackend: backend)
        #expect(!model.sync.isConfigured)
        #expect(!model.sync.model.isConfigured)
        await model.start()
        model.sync.setActive(true)
        model.sync.setEnabled(true)
        model.sync.syncNow()
        _ = await model.perform(.createLane("Rust"), announce: false)
        try await Task.sleep(for: .milliseconds(200))
        #expect(backend.asked.value == 0)
        #expect(!model.sync.isReady)
        #expect(model.sync.model.phase == .off)
        await model.shutDown()
    }

    /// The test host's own Info.plist names no container, so the default wiring is off too.
    @Test func theDefaultBuildHasNoContainer() {
        #expect(!SyncConfiguration(bundle: .main).isConfigured)
        #expect(!RemoteNotifications.shouldRegister(SyncConfiguration(bundle: .main)))
        #expect(RemoteNotifications.shouldRegister(SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds")))
    }

    /// Enabling sync turns the outbox on in the real store, and a local command then reaches
    /// the engine as a pending record change.
    @Test func aLocalCommandReachesTheEngine() async throws {
        let home = home()
        defer { try? FileManager.default.removeItem(at: home) }
        let backend = FakeBackend()
        let model = AppModel(
            home: home, shared: home.appending(path: "shared"), syncConfiguration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"), syncBackend: backend)
        await model.start()
        try await wait("the sync store") { model.sync.isReady }
        model.sync.setEnabled(true)
        try await wait("the engine") { backend.asked.value > 0 && model.sync.model.phase == .idle }

        let lane = try #require(await model.perform(.createLane("Rust"), announce: false)?.id)
        try await wait("the lane in the engine's queue") {
            backend.control.pendingChanges.contains { change in
                if case .save(let id) = change { id.recordName == "section.\(lane)" } else { false }
            }
        }
        await model.shutDown()
    }

    /// Records applied by sync reach the screens through the core's change callback.
    @Test func aSyncApplyReloadsTheScreens() async throws {
        let home = home()
        defer { try? FileManager.default.removeItem(at: home) }
        let model = AppModel(home: home, shared: home.appending(path: "shared"), syncConfiguration: .unconfigured)
        await model.start()
        #expect(model.lanes.isEmpty)
        let section = "0b1f6f0e-6d56-4c1b-8d0a-222222222222"
        // Talk to the same core the model owns, through the sync envelope.
        let store = await model.syncStoreForTesting()
        let sync = try #require(store)
        try await sync.enable()
        let report = try await sync.apply([
            SyncRecord(
                kind: .section, id: section, modifiedAt: 1_765_300_000_100,
                payload: Data(#"{"name":"From the Mac","kind":"evergreen","position":0,"is_focus":false}"#.utf8))
        ])
        #expect(report.applied == 1)
        try await wait("the lane on screen") { model.lanes.map(\.name) == ["From the Mac"] }
        await model.shutDown()
    }
}
