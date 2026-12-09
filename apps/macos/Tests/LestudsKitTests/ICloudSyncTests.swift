import AppKit
import CloudKit
import Foundation
import LestudsSync
import SwiftUI
import Testing

@testable import LestudsKit

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    func bump() { lock.withLock { n += 1 } }
    var value: Int { lock.withLock { n } }
}

/// A sync store that answers "off, nothing pending", so a coordinator can start on it.
private struct IdleStore: SyncStore {
    func call(_ request: SyncRequest) async throws -> SyncResponse {
        switch request {
        case .status: .status(SyncStoreStatus(enabled: false))
        case .pending: .pending([])
        case .pendingIDs: .pendingIDs([])
        case .loadState: .state(nil)
        case .apply: .applied(ApplyReport())
        default: .ok
        }
    }
}

/// A backend that must never be asked for anything.
private struct ForbiddenBackend: SyncBackend {
    let touched: Counter
    func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl {
        touched.bump()
        throw SyncSetupError.notEntitled("test")
    }

    func accountStatus() async -> AccountStatus {
        touched.bump()
        return .unknown
    }
}

@Suite struct ICloudSyncCopyTests {
    @Test func statusLineFollowsThePhase() {
        typealias Copy = ICloudSyncCopy
        #expect(Copy.status(phase: .off, pending: 3) == "Off")
        #expect(Copy.status(phase: .syncing, pending: 0) == "Syncing…")
        #expect(Copy.status(phase: .idle, pending: 0) == "Up to date")
        #expect(Copy.status(phase: .idle, pending: 1) == "1 change waiting")
        #expect(Copy.status(phase: .idle, pending: 7) == "7 changes waiting")
        #expect(Copy.status(phase: .error("iCloud storage is full."), pending: 2) == "iCloud storage is full.")
    }

    @Test func accountAndLastSyncedAreReadable() {
        typealias Copy = ICloudSyncCopy
        let now = Date(timeIntervalSince1970: 1_765_400_000)
        let en = Locale(identifier: "en_US")
        #expect(Copy.lastSynced(nil, now: now, locale: en) == "Never")
        #expect(Copy.lastSynced(now.addingTimeInterval(-10), now: now, locale: en) == "Just now")
        #expect(Copy.lastSynced(now.addingTimeInterval(-300), now: now, locale: en) == "5 minutes ago")
        #expect(Copy.account(.available) == "Signed in")
        #expect(Copy.account(.noAccount).hasPrefix("Not signed in"))
        #expect(Set([AccountStatus.available, .noAccount, .restricted, .couldNotDetermine, .unknown].map(Copy.account)).count == 5)
    }

    @Test func syncNowOnlyWhenOnReadyAndIdle() {
        typealias Copy = ICloudSyncCopy
        #expect(!Copy.canSyncNow(phase: .off, ready: true))
        #expect(!Copy.canSyncNow(phase: .syncing, ready: true))
        #expect(!Copy.canSyncNow(phase: .idle, ready: false))
        #expect(Copy.canSyncNow(phase: .idle, ready: true))
        #expect(Copy.canSyncNow(phase: .error("x"), ready: true))
        #expect(Copy.isOn(.idle) && Copy.isOn(.error("x")) && !Copy.isOn(.off))
    }
}

@MainActor @Suite struct ICloudSectionLayoutTests {
    @Test func theSectionLaysOutInEveryBuildState() throws {
        _ = Fonts.register()
        for container in [nil, "iCloud.dev.lestuds"] {
            let host = MacSyncHost(configuration: SyncConfiguration(containerIdentifier: container), openStore: { nil })
            let view = ICloudSyncSection(host: host, model: host.model).environment(\.palette, .light)
            let hosting = NSHostingView(rootView: view)
            hosting.frame = NSRect(x: 0, y: 0, width: 900, height: 400)
            hosting.layoutSubtreeIfNeeded()
            #expect(hosting.fittingSize.height > 60)
        }
    }
}

@MainActor @Suite struct MacSyncHostTests {
    @Test func aBuildWithoutAContainerNeverOpensTheStoreOrTouchesCloudKit() async throws {
        let opened = Counter()
        let touched = Counter()
        let host = MacSyncHost(
            configuration: SyncConfiguration(infoDictionary: ["LestudsCloudContainer": "$(LESTUDS_CLOUD_CONTAINER)"]),
            backend: ForbiddenBackend(touched: touched), interval: .milliseconds(10),
            openStore: { opened.bump(); return IdleStore() })
        host.coreDidPush()
        host.setActive(true)
        host.setEnabled(true)
        host.syncNow()
        try await Task.sleep(for: .milliseconds(150))
        #expect(opened.value == 0)
        #expect(touched.value == 0)
        #expect(!host.isReady)
        #expect(!host.model.isConfigured)
        #expect(host.model.phase == .off)
    }

    @Test func aConfiguredBuildOpensTheStoreOnceAfterTheFirstPush() async throws {
        let opened = Counter()
        let host = MacSyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: ForbiddenBackend(touched: Counter()), interval: .milliseconds(10),
            openStore: { opened.bump(); return IdleStore() })
        #expect(host.model.isConfigured)
        host.coreDidPush()
        host.coreDidPush()
        for _ in 0..<100 where !host.isReady { try await Task.sleep(for: .milliseconds(10)) }
        #expect(host.isReady)
        #expect(opened.value == 1)
        host.coreDidPush()
        try await Task.sleep(for: .milliseconds(30))
        #expect(opened.value == 1)
    }

    @Test func aStoreThatWillNotOpenShowsAnErrorAndCanTryAgain() async throws {
        let attempts = Counter()
        let host = MacSyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: ForbiddenBackend(touched: Counter()), interval: .milliseconds(10),
            openStore: { attempts.bump(); return nil })
        host.coreDidPush()
        for _ in 0..<100 where host.model.phase == .off { try await Task.sleep(for: .milliseconds(10)) }
        #expect(host.model.phase == .error(ICloudSyncCopy.storeUnavailable))
        #expect(!host.isReady)
        host.coreDidPush()
        for _ in 0..<100 where attempts.value < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(attempts.value == 2)
    }

    @Test func theFirstPushFromTheCoreStartsSyncExactlyOnce() async throws {
        let opened = Counter()
        let host = MacSyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"),
            backend: ForbiddenBackend(touched: Counter()),
            openStore: { opened.bump(); return IdleStore() })
        let store = AppStore(bridge: NullBridge())
        store.sync = host
        let (state, _) = try Fixture.state("settings")
        store.apply(.state(state, effects: []))
        store.apply(.state(state, effects: []))
        #expect(store.state != nil)
        for _ in 0..<100 where opened.value == 0 { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(50))
        #expect(opened.value == 1)
    }
}

/// Run SQL on a home's database with the system sqlite3 (a second connection: the triggers
/// capture the change as they do for any writer) and return its output.
@discardableResult
private func sqlite(_ home: String, _ sql: String) throws -> String {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
    process.arguments = [home + "/lestuds.db", sql]
    let out = Pipe()
    process.standardOutput = out
    process.standardError = out
    try process.run()
    process.waitUntilExit()
    return String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        .trimmingCharacters(in: .whitespacesAndNewlines)
}

/// The real Rust store through the real C ABI, from Swift.
@Suite struct MacSyncStoreTests {
    private func tempHome() throws -> String {
        let dir = FileManager.default.temporaryDirectory.appending(path: "lestuds-sync-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir.path
    }

    @Test func theTypedContractRunsAgainstTheRealStore() async throws {
        let store = try #require(await MacSyncStore.open(home: tempHome()))
        let status = try await store.status()
        #expect(!status.enabled)
        #expect(status.pending == 0)

        try await store.enable()
        #expect(try await store.status().enabled)
        #expect(try await store.loadState() == nil)
        try await store.saveState("QUJD")
        #expect(try await store.loadState() == "QUJD")
        #expect(try await store.pendingIDs().isEmpty)

        let section = "0b1f6f0e-6d56-4c1b-8d0a-222222222222"
        let item = "0b1f6f0e-6d56-4c1b-8d0a-111111111111"
        let records = [
            SyncRecord(
                kind: .section, id: section, modifiedAt: 1_765_300_000_100,
                payload: Data(#"{"name":"Rust","kind":"evergreen","position":0,"is_focus":false,"colour":2}"#.utf8),
                systemFields: "c2VjdGlvbg=="),
            SyncRecord(
                kind: .item, id: item, modifiedAt: 1_765_300_000_200,
                payload: Data(#"{"title":"A long read","medium":"article","section_id":"\#(section)","state":"queued","priority":1.0,"extraction_status":"ok","url":"https://example.com/a","added_at":"2026-12-01T10:00:00Z"}"#.utf8),
                systemFields: "aXRlbQ=="),
        ]
        let report = try await store.apply(records)
        #expect(report.applied == 2)
        #expect(report.dropped == 0)
        #expect(report.localWon.isEmpty)
        // Applying remote records does not echo into the outbox.
        #expect(try await store.pendingIDs().isEmpty)

        // A remote deletion with modified_at 0, as CloudKit reports it.
        let removal = try await store.apply([SyncRecord(kind: .item, id: item, modifiedAt: 0, deleted: true)])
        #expect(removal.applied == 1)

        // An invalid record is dropped with a reason, not fatal.
        let bad = try await store.apply([SyncRecord(kind: .item, id: "not-a-uuid", modifiedAt: 1, payload: Data("{}".utf8))])
        #expect(bad.dropped == 1)
        #expect(bad.droppedRecords.first?.id == "not-a-uuid")

        try await store.reset()
        let afterReset = try await store.pendingIDs()
        #expect(afterReset.contains { $0.kind == .section && $0.id == section })
        try await store.disable()
        #expect(try await !store.status().enabled)
        #expect(try await store.pendingIDs().isEmpty)
    }

    /// Two real stores, two handlers and a relay in place of iCloud: the Swift half of sync
    /// (mapper, handler, contract) against the Rust half, end to end.
    @Test func twoRealStoresConvergeThroughTheHandlersAndARelay() async throws {
        let homeA = try tempHome()
        let homeB = try tempHome()
        let storeA = try #require(await MacSyncStore.open(home: homeA))
        let storeB = try #require(await MacSyncStore.open(home: homeB))
        try await storeA.enable()
        try await storeB.enable()
        let assets = AssetStaging(directory: FileManager.default.temporaryDirectory.appending(path: "lestuds-assets-\(UUID().uuidString)"))
        let handlerA = SyncEventHandler(store: storeA, assets: assets, retryDelay: .zero)
        let handlerB = SyncEventHandler(store: storeB, assets: assets, retryDelay: .zero)
        let controlA = NoopControl()
        let controlB = NoopControl()
        let section = "0b1f6f0e-6d56-4c1b-8d0a-222222222222"

        /// One send from `from`, relayed as a fetch to `to`. Returns what travelled.
        func relay(from: SyncEventHandler, fromControl: NoopControl, to: SyncEventHandler, toControl: NoopControl) async throws -> OutgoingBatch {
            await from.reconcile(control: fromControl)
            let batch = try #require(await from.nextBatch(control: fromControl) { _ in true })
            await from.handle(.sentRecordZoneChanges(SentRecords(saved: batch.saves, deleted: batch.deletes)), control: fromControl)
            await to.handle(.fetchedRecordZoneChanges(modifications: batch.saves, deletions: batch.deletes), control: toControl)
            return batch
        }

        // A creates a lane.
        try sqlite(homeA, "INSERT INTO sections (id, name, name_key, kind, position) VALUES ('\(section)', 'Rust', 'rust', 'evergreen', 0)")
        let created = try await relay(from: handlerA, fromControl: controlA, to: handlerB, toControl: controlB)
        #expect(created.saves.map(\.recordID.recordName) == ["section.\(section)"])
        #expect(try sqlite(homeB, "SELECT name FROM sections WHERE id = '\(section)'") == "Rust")
        // Sent was acknowledged and the apply did not echo back.
        #expect(try await storeA.pendingIDs().isEmpty)
        #expect(try await storeB.pendingIDs().isEmpty)

        // B renames it. The send carries A's change tag, because the ack stored it.
        try await Task.sleep(for: .milliseconds(5))
        try sqlite(homeB, "UPDATE sections SET name = 'Rust lang', name_key = 'rust lang' WHERE id = '\(section)'")
        let renamed = try await relay(from: handlerB, fromControl: controlB, to: handlerA, toControl: controlA)
        #expect(renamed.saves.count == 1)
        #expect(try sqlite(homeA, "SELECT name FROM sections WHERE id = '\(section)'") == "Rust lang")
        #expect(try await storeA.pendingIDs().isEmpty)

        // A deletes it. The delete travels as a CloudKit deletion with no payload.
        try await Task.sleep(for: .milliseconds(5))
        try sqlite(homeA, "DELETE FROM sections WHERE id = '\(section)'")
        let deleted = try await relay(from: handlerA, fromControl: controlA, to: handlerB, toControl: controlB)
        #expect(deleted.deletes.map(\.recordName) == ["section.\(section)"])
        #expect(try sqlite(homeB, "SELECT count(*) FROM sections WHERE id = '\(section)'") == "0")
        #expect(try await storeA.pendingIDs().isEmpty)
        #expect(try await storeB.pendingIDs().isEmpty)
        assets.purge()
    }

    @Test func fetchedCloudKitRecordsReachTheRealStoreThroughTheHandler() async throws {
        let store = try #require(await MacSyncStore.open(home: tempHome()))
        try await store.enable()
        let mapper = RecordMapper()
        let assets = AssetStaging(directory: FileManager.default.temporaryDirectory.appending(path: "lestuds-assets-\(UUID().uuidString)"))
        let section = "0b1f6f0e-6d56-4c1b-8d0a-222222222222"
        let item = "0b1f6f0e-6d56-4c1b-8d0a-111111111111"
        let section1 = try mapper.makeRecord(
            from: SyncRecord(kind: .section, id: section, modifiedAt: 1_765_300_000_100, payload: Data(#"{"name":"Rust","kind":"evergreen","position":0,"is_focus":false}"#.utf8)),
            assets: assets)
        let item1 = try mapper.makeRecord(
            from: SyncRecord(
                kind: .item, id: item, modifiedAt: 1_765_300_000_200,
                payload: Data(#"{"title":"Read me","medium":"article","section_id":"\#(section)","state":"queued","priority":1.0,"extraction_status":"ok","added_at":"2026-12-01T10:00:00Z"}"#.utf8)),
            assets: assets)
        let content1 = try mapper.makeRecord(
            from: SyncRecord(kind: .content, id: item, modifiedAt: 1_765_300_000_300, payload: Data(#"{"html":"<p>hello world</p>","text":"hello world","word_count":2}"#.utf8)),
            assets: assets)

        let handler = SyncEventHandler(store: store, assets: assets, retryDelay: .zero)
        let control = NoopControl()
        await handler.handle(.fetchedRecordZoneChanges(modifications: [item1, content1, section1], deletions: []), control: control)

        // Nothing is waiting to go back: the apply did not echo.
        #expect(try await store.pendingIDs().isEmpty)
        let status = try await store.status()
        #expect(status.lastAppliedAt != nil)
        #expect(status.deferred == 0)

        // CloudKit deletes the item: the tombstone applies with modified_at 0.
        await handler.handle(.fetchedRecordZoneChanges(modifications: [], deletions: [mapper.recordID(kind: .item, id: item), mapper.recordID(kind: .content, id: item)]), control: control)
        #expect(try await store.pendingIDs().isEmpty)
        assets.purge()
    }
}

private final class NoopControl: SyncEngineControl, @unchecked Sendable {
    private let lock = NSLock()
    private var pending: [PendingChange] = []
    var pendingChanges: [PendingChange] { lock.withLock { pending } }
    func add(_ changes: [PendingChange]) { lock.withLock { for c in changes where !pending.contains(c) { pending.append(c) } } }
    func remove(_ changes: [PendingChange]) { lock.withLock { pending.removeAll { changes.contains($0) } } }
    func ensureZone(_ zoneID: CKRecordZone.ID) {}
    func fetchChanges() async throws {}
    func sendChanges() async throws {}
}

private final class NullBridge: CoreBridge {
    func send(_ json: String) {}
}
