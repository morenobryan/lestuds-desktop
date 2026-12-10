import AppKit
import CloudKit
import Foundation
import LestudsSync
import Testing

@testable import LestudsKit

final class FakeBridge: CoreBridge, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String] = []
    var sent: [String] { lock.withLock { storage } }
    func send(_ json: String) { lock.withLock { storage.append(json) } }
}

@MainActor
private func makeStore(
    bridge: FakeBridge = FakeBridge(),
    pasteboard: NSPasteboard? = nil,
    opened: Box<[URL]> = Box([]),
    closed: Box<Int> = Box(0)
) -> AppStore {
    let store = AppStore(
        bridge: bridge,
        pasteboard: pasteboard ?? NSPasteboard(name: NSPasteboard.Name("lestuds.test.\(UUID())")),
        openURL: { opened.value.append($0) })
    store.onClosed = { closed.value += 1 }
    return store
}

@MainActor final class Box<T> {
    var value: T
    init(_ value: T) { self.value = value }
}

@MainActor @Suite struct AppStoreTests {
    @Test func sendRecordsTheCommandJSON() {
        let bridge = FakeBridge()
        let store = makeStore(bridge: bridge)
        store.send(.toggleSearch)
        store.send(.navigate(.inbox))
        #expect(bridge.sent == [#"{"type":"toggleSearch"}"#, #"{"type":"navigate","view":"inbox"}"#])
    }

    @Test func applyingAStateReplacesIt() throws {
        let store = makeStore()
        let (state, effects) = try Fixture.state("bench")
        store.apply(.state(state, effects: effects))
        #expect(store.state?.view == .bench)
        #expect(store.fatal == nil)
    }

    @Test func closedCallsTheTerminationHookOnce() throws {
        let closed = Box(0)
        let store = makeStore(closed: closed)
        let (state, _) = try Fixture.state("bench")
        store.apply(.state(state, effects: [.closed]))
        store.apply(.state(state, effects: [.closed]))
        #expect(closed.value == 1)
    }

    @Test func copyTextWritesThePasteboard() throws {
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("lestuds.test.\(UUID())"))
        let store = makeStore(pasteboard: pasteboard)
        let (state, _) = try Fixture.state("settings")
        store.apply(.state(state, effects: [.copyText("token-123")]))
        #expect(pasteboard.string(forType: .string) == "token-123")
    }

    @Test func openUrlOpensOnlyParsableURLs() throws {
        let opened = Box<[URL]>([])
        let store = makeStore(opened: opened)
        let (state, _) = try Fixture.state("bench")
        store.apply(.state(state, effects: [.openUrl("https://example.com/a")]))
        #expect(opened.value == [URL(string: "https://example.com/a")!])
    }

    @Test func fatalIsRecordedAndReported() {
        let store = makeStore()
        var reported: [String] = []
        store.onFatal = { reported.append($0) }
        store.apply(.fatal("boom"))
        #expect(store.fatal == "boom")
        #expect(reported == ["boom"])
    }

    private func fixtureText(_ name: String) throws -> String {
        try String(
            contentsOf: #require(
                Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures")),
            encoding: .utf8)
    }

    @Test func receiveAppliesValidPushesInOrderAndReportsTheDrop() throws {
        let store = makeStore()
        var seen: [Screen] = []
        var drops: [String] = []
        store.onPush = { if case .state(let state, _) = $0 { seen.append(state.view) } }
        store.onDrop = { drops.append($0) }
        store.receive([try fixtureText("bench"), "not json", try fixtureText("inbox")])
        #expect(seen == [.bench, .inbox])
        #expect(store.state?.view == .inbox)
        #expect(store.droppedPushes == 1)
        #expect(drops.count == 1)
        // The reason names the failure, never the payload.
        #expect(!drops[0].contains("not json"))
    }

    /// The reader fixture as a push with its body left out, under `key`.
    private func bodylessReader(key: String) throws -> String {
        var json = try #require(
            JSONSerialization.jsonObject(with: Data(fixtureText("reader").utf8)) as? [String: Any])
        var state = try #require(json["state"] as? [String: Any])
        var reader = try #require(state["reader"] as? [String: Any])
        reader["blocks"] = NSNull()
        reader["documentKey"] = key
        state["reader"] = reader
        json["state"] = state
        return String(decoding: try JSONSerialization.data(withJSONObject: json), as: UTF8.self)
    }

    @Test func aReaderPushWithoutBlocksReusesTheStoredBody() throws {
        let store = makeStore()
        store.receive([try fixtureText("reader")])
        let body = try #require(store.state?.reader?.blocks)
        #expect(!body.omitted && !body.items.isEmpty)
        store.receive([try bodylessReader(key: "00000000-0000-4000-8000-000000000001")])
        #expect(store.state?.reader?.blocks == body)
        #expect(store.droppedPushes == 0)
    }

    @Test func aBodylessPushForAnotherKeyIsReportedAndLeavesNoStaleBody() throws {
        let store = makeStore()
        var drops: [String] = []
        store.onDrop = { drops.append($0) }
        store.receive([try fixtureText("reader"), try bodylessReader(key: "another-document")])
        #expect(store.state?.reader?.blocks.items.isEmpty == true)
        #expect(drops == ["reader body missing for its document key"])
    }

    @Test func closingTheReaderForgetsTheBody() throws {
        let store = makeStore()
        store.receive([try fixtureText("reader"), try fixtureText("bench"), try bodylessReader(key: "00000000-0000-4000-8000-000000000001")])
        #expect(store.state?.reader?.blocks.items.isEmpty == true)
    }

    @Test func aDroppedPushNeverRunsItsEffects() throws {
        let closed = Box(0)
        let store = makeStore(closed: closed)
        store.receive([#"{"kind":"state","state":{},"effects":[{"type":"closed"}]}"#])
        #expect(closed.value == 0)
        #expect(store.droppedPushes == 1)
    }

    @Test func anUnencodableCommandIsCountedNotSentAsEmptyJSON() {
        let bridge = FakeBridge()
        let store = makeStore(bridge: bridge)
        var drops: [String] = []
        store.onDrop = { drops.append($0) }
        store.send(.readerScrolled(.nan))
        #expect(bridge.sent.isEmpty)
        #expect(store.droppedCommands == 1)
        #expect(drops.count == 1)
    }

    @Test func commandVOutsideAFieldSendsPasteFromThePasteboard() {
        let bridge = FakeBridge()
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("lestuds.test.\(UUID())"))
        pasteboard.clearContents()
        pasteboard.setString("https://example.com/p", forType: .string)
        let store = makeStore(bridge: bridge, pasteboard: pasteboard)
        let key = KeyEventInfo(key: "v", modifiers: Modifiers(command: true))
        #expect(store.handle(key: key, editing: nil))
        #expect(bridge.sent == [#"{"text":"https://example.com/p","type":"paste"}"#])
    }

    @Test func commandVInsideAFieldIsLeftToTheField() {
        let bridge = FakeBridge()
        let store = makeStore(bridge: bridge)
        let key = KeyEventInfo(key: "v", modifiers: Modifiers(command: true))
        #expect(!store.handle(key: key, editing: .newLane))
        #expect(bridge.sent.isEmpty)
    }

    @Test func forwardedKeysSendAKeyCommand() {
        let bridge = FakeBridge()
        let store = makeStore(bridge: bridge)
        #expect(store.handle(key: KeyEventInfo(key: "j", isRepeat: true), editing: nil))
        #expect(bridge.sent.count == 1)
        #expect(bridge.sent[0].contains(#""key":"j""#))
        #expect(bridge.sent[0].contains(#""repeat":true"#))
        #expect(!store.handle(key: KeyEventInfo(key: "q", modifiers: Modifiers(command: true)), editing: nil))
        #expect(bridge.sent.count == 1)
    }
}

@Suite struct PushBufferTests {
    private let plain = #"{"kind":"state","coalesce":true,"state":{"n":1},"effects":[]}"#
    private let plain2 = #"{"kind":"state","coalesce":true,"state":{"n":2},"effects":[]}"#
    private let withEffect = #"{"kind":"state","coalesce":false,"state":{"n":3},"effects":[{"type":"closed"}]}"#
    private let withBody = #"{"kind":"state","coalesce":false,"state":{"n":4},"effects":[]}"#

    @Test func plainStatesCoalesceToTheLatestAndScheduleOneHop() {
        let buffer = PushBuffer()
        #expect(buffer.push(plain))
        #expect(!buffer.push(plain2))
        #expect(buffer.drain() == [plain2])
        #expect(buffer.drain().isEmpty)
        #expect(buffer.push(plain))
    }

    @Test func pushesCarryingEffectsAreNeverDropped() {
        let buffer = PushBuffer()
        _ = buffer.push(plain)
        _ = buffer.push(withEffect)
        _ = buffer.push(plain2)
        #expect(buffer.drain() == [plain, withEffect, plain2])
    }

    @Test func aPushCarryingTheReaderBodyIsNeverCoalescedAway() {
        let buffer = PushBuffer()
        _ = buffer.push(plain)
        _ = buffer.push(withBody)
        _ = buffer.push(plain2)
        #expect(buffer.drain() == [plain, withBody, plain2])
    }

    @Test func aStatePushWithoutTheFlagIsKept() {
        let buffer = PushBuffer()
        let old = #"{"kind":"state","state":{"n":1},"effects":[]}"#
        _ = buffer.push(old)
        _ = buffer.push(plain)
        #expect(buffer.drain() == [old, plain])
    }

    @Test func fatalIsKept() {
        let buffer = PushBuffer()
        let fatal = #"{"kind":"fatal","message":"x"}"#
        _ = buffer.push(plain)
        _ = buffer.push(fatal)
        _ = buffer.push(plain2)
        #expect(buffer.drain() == [plain, fatal, plain2])
    }
}

/// A sync store that is on, has nothing pending, and counts `pending_ids` reads.
private final class CountingStore: SyncStore, @unchecked Sendable {
    private let lock = NSLock()
    private var reads = 0
    var pendingReads: Int { lock.withLock { reads } }
    func call(_ request: SyncRequest) async throws -> SyncResponse {
        switch request {
        case .status: return .status(SyncStoreStatus(enabled: true))
        case .pendingIDs:
            lock.withLock { reads += 1 }
            return .pendingIDs([])
        case .pending: return .pending([])
        case .loadState: return .state(nil)
        default: return .ok
        }
    }
}

private struct QuietControl: SyncEngineControl {
    var pendingChanges: [PendingChange] { [] }
    func add(_ changes: [PendingChange]) {}
    func remove(_ changes: [PendingChange]) {}
    func ensureZone(_ zoneID: CKRecordZone.ID) {}
    func fetchChanges() async throws {}
    func sendChanges() async throws {}
}

private struct QuietBackend: SyncBackend {
    func makeEngine(stateData: Data?, handler: SyncEventHandler) throws -> any SyncEngineControl { QuietControl() }
    func accountStatus() async -> AccountStatus { .available }
}

@MainActor @Suite struct SyncNudgeTests {
    private func fixtureText(_ name: String) throws -> String {
        try String(
            contentsOf: #require(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures")),
            encoding: .utf8)
    }

    private func readyStore(_ counting: CountingStore, bridge: FakeBridge) async throws -> AppStore {
        let host = SyncHost(
            configuration: SyncConfiguration(containerIdentifier: "iCloud.dev.lestuds"), backend: QuietBackend(),
            interval: .seconds(60), openStore: { counting })
        let store = AppStore(bridge: bridge)
        store.syncDelay = .milliseconds(20)
        store.sync = host
        store.receive([try fixtureText("bench")])
        for _ in 0..<300 where !host.isReady || counting.pendingReads == 0 { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(100))
        return store
    }

    /// S4: a command's result reaches sync's outbox without waiting for the poll.
    @Test func aPushAfterACommandNudgesSyncOnce() async throws {
        let counting = CountingStore()
        let store = try await readyStore(counting, bridge: FakeBridge())
        let baseline = counting.pendingReads
        store.send(.refresh)
        store.receive([try fixtureText("bench")])
        store.receive([try fixtureText("bench")])
        for _ in 0..<300 where counting.pendingReads == baseline { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(100))
        #expect(counting.pendingReads == baseline + 1)
    }

    @Test func aPushWithNoCommandBeforeItDoesNotNudge() async throws {
        let counting = CountingStore()
        let store = try await readyStore(counting, bridge: FakeBridge())
        let baseline = counting.pendingReads
        store.receive([try fixtureText("bench")])
        try await Task.sleep(for: .milliseconds(150))
        #expect(counting.pendingReads == baseline)
    }

    /// S1: rows sync wrote reach the screen by asking the core to refresh, once per burst.
    @Test func remoteWritesAskTheCoreToRefreshOncePerBurst() async throws {
        let bridge = FakeBridge()
        let store = AppStore(bridge: bridge)
        store.syncDelay = .milliseconds(20)
        store.remoteChangesApplied()
        store.remoteChangesApplied()
        store.remoteChangesApplied()
        for _ in 0..<200 where bridge.sent.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(80))
        #expect(bridge.sent == [#"{"type":"refresh"}"#])
        store.remoteChangesApplied()
        for _ in 0..<200 where bridge.sent.count < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(bridge.sent.count == 2)
    }
}
