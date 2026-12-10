import Foundation
import LestudsCommon
import Testing
@testable import LestudsMobileKit

/// The real Rust core, opened on a temporary home, called the way the app calls it.
@Suite struct LiveCoreTests {
    /// A temporary root holding the library (`data`) and the App Group stand-in (`shared`).
    private func makeHome() -> URL {
        FileManager.default.temporaryDirectory.appending(path: "lestuds-test-\(UUID().uuidString)", directoryHint: .isDirectory)
    }

    private func open(_ root: URL, onChange: @escaping @Sendable () -> Void = {}) throws -> MobileCore {
        try MobileCore(home: root.appending(path: "data"), shared: root.appending(path: "shared"), onChange: onChange)
    }

    @Test func openCallAndClose() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let core = try open(home)

        let lane = try await core.send(.createLane("Rust")).asDone.id.map { $0 } ?? ""
        #expect(!lane.isEmpty)
        let added = try await core.send(.addEntry(title: "Write tests", medium: .project, lane: lane, minutes: 10, url: nil, notes: nil)).asDone
        let id = try #require(added.id)

        let bench = try await core.send(.bench(minutes: 15, place: .desk, lane: nil)).asBench
        #expect(bench.rows.map(\.id) == [id])
        #expect(bench.rows.first?.title == "Write tests")

        let completed = try await core.send(.complete(id)).asDone
        let token = try #require(completed.undo?.token)
        let after = try await core.send(.bench(minutes: 15, place: .desk, lane: nil)).asBench
        #expect(after.rows.isEmpty)

        _ = try await core.send(.undo(token)).asDone
        let restored = try await core.send(.bench(minutes: 15, place: .desk, lane: nil)).asBench
        #expect(restored.rows.map(\.id) == [id])

        let error = await core.send(.item("not-a-uuid"))
        if case .error = error {} else { Issue.record("a bad id must be an error response") }

        await core.close()
        if case .error(let message) = await core.send(.lanes) { #expect(message.contains("closed")) } else { Issue.record("closed core must refuse") }
        await core.close()
    }

    @Test func shareCapturesAreIngested() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let core = try open(home)
        // A file written by the share extension's writer, taken in by the real core.
        try CaptureFile(url: "https://example.invalid/shared", title: "Shared page").write(in: home.appending(path: "shared"))
        let report = try await core.send(.ingestCaptures).asIngested
        #expect(report.captured == 1)
        #expect(report.rejected.isEmpty)
        let files = try FileManager.default.contentsOfDirectory(atPath: CaptureFile.directory(in: home.appending(path: "shared")).path)
        #expect(files.isEmpty)
        let inbox = try await core.send(.inbox).asInbox
        #expect(inbox.items.map(\.url) == ["https://example.invalid/shared"])
        await core.close()
    }

    @Test func widgetSnapshotIsReadableByTheWidgetDecoder() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let core = try open(home)
        let lane = try await core.send(.createLane("Essays")).asDone.id ?? ""
        _ = try await core.send(.addEntry(title: "A short one", medium: .podcast, lane: lane, minutes: 5, url: nil, notes: nil)).asDone
        guard case .widget(let path, let snapshot) = await core.send(.widgetSnapshot(minutes: 15)) else {
            Issue.record("expected a widget response")
            return
        }
        #expect(path.hasSuffix("widget.json"))
        let loaded = try #require(WidgetFile.load(from: home.appending(path: "shared")))
        #expect(loaded == snapshot)
        #expect(loaded.rows.map(\.title) == ["A short one"])
        #expect(loaded.rows.first?.statusLabel == "Now")
        await core.close()
    }

    @Test func theChangeCallbackFiresWhenExtractionRuns() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let fired = Counter()
        let core = try open(home) { fired.bump() }
        // An unresolvable host fails fast and still counts as a finished job.
        _ = try await core.send(.captureLink("https://nonexistent.invalid/a")).asDone
        for _ in 0..<150 where fired.value == 0 { try await Task.sleep(for: .milliseconds(100)) }
        #expect(fired.value > 0)
        await core.close()
    }

    @Test func aLibraryLeftInTheSharedFolderMovesToThePrivateHome() async throws {
        let root = makeHome()
        defer { try? FileManager.default.removeItem(at: root) }
        let shared = root.appending(path: "shared")
        // An earlier build kept the library in the shared folder.
        let old = try MobileCore(home: shared, shared: shared) {}
        _ = try await old.send(.createLane("Kept")).asDone
        await old.close()
        #expect(FileManager.default.fileExists(atPath: shared.appending(path: "lestuds.db").path))

        let core = try open(root)
        let lanes = try await core.send(.lanes).asLanes
        #expect(lanes.lanes.map(\.name) == ["Kept"])
        await core.close()
        #expect(FileManager.default.fileExists(atPath: root.appending(path: "data/lestuds.db").path))
        #expect(!FileManager.default.fileExists(atPath: shared.appending(path: "lestuds.db").path))
    }

    @Test func syncCallsRunWhileAScreenCallIsInFlight() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let core = try open(home)
        // Both paths answer, and the concurrent one needs no turn on the actor.
        async let screens = core.send(.lanes)
        let status = await core.sendRawConcurrently(#"{"type":"sync","request":{"call":"status"}}"#)
        _ = await screens
        #expect(status.contains(#""result":"status""#))
        await core.close()
        #expect(await core.sendRawConcurrently("{}").isEmpty)
    }

    @Test func openingAnUnusableHomeThrowsTheCoresReason() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "lestuds-notadir-\(UUID().uuidString)")
        try Data("x".utf8).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        #expect(throws: CoreError.self) { try MobileCore(home: file, shared: file.appending(path: "shared")) {} }
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.withLock { count } }
    func bump() { lock.withLock { count += 1 } }
}
