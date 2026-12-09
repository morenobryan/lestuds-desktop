import Foundation
import LestudsCommon
import Testing
@testable import LestudsMobileKit

/// The real Rust core, opened on a temporary home, called the way the app calls it.
@Suite struct LiveCoreTests {
    private func makeHome() -> URL {
        FileManager.default.temporaryDirectory.appending(path: "lestuds-test-\(UUID().uuidString)", directoryHint: .isDirectory)
    }

    @Test func openCallAndClose() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let core = try MobileCore(home: home) {}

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
        let core = try MobileCore(home: home) {}
        // A file written by the share extension's writer, taken in by the real core.
        try CaptureFile(url: "https://example.invalid/shared", title: "Shared page").write(in: home)
        let report = try await core.send(.ingestCaptures).asIngested
        #expect(report.captured == 1)
        #expect(report.rejected.isEmpty)
        let files = try FileManager.default.contentsOfDirectory(atPath: CaptureFile.directory(in: home).path)
        #expect(files.isEmpty)
        let inbox = try await core.send(.inbox).asInbox
        #expect(inbox.items.map(\.url) == ["https://example.invalid/shared"])
        await core.close()
    }

    @Test func widgetSnapshotIsReadableByTheWidgetDecoder() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let core = try MobileCore(home: home) {}
        let lane = try await core.send(.createLane("Essays")).asDone.id ?? ""
        _ = try await core.send(.addEntry(title: "A short one", medium: .podcast, lane: lane, minutes: 5, url: nil, notes: nil)).asDone
        guard case .widget(let path, let snapshot) = await core.send(.widgetSnapshot(minutes: 15)) else {
            Issue.record("expected a widget response")
            return
        }
        #expect(path.hasSuffix("widget.json"))
        let loaded = try #require(WidgetFile.load(from: home))
        #expect(loaded == snapshot)
        #expect(loaded.rows.map(\.title) == ["A short one"])
        #expect(loaded.rows.first?.statusLabel == "Now")
        await core.close()
    }

    @Test func theChangeCallbackFiresWhenExtractionRuns() async throws {
        let home = makeHome()
        defer { try? FileManager.default.removeItem(at: home) }
        let fired = Counter()
        let core = try MobileCore(home: home) { fired.bump() }
        // An unresolvable host fails fast and still counts as a finished job.
        _ = try await core.send(.captureLink("https://nonexistent.invalid/a")).asDone
        for _ in 0..<150 where fired.value == 0 { try await Task.sleep(for: .milliseconds(100)) }
        #expect(fired.value > 0)
        await core.close()
    }

    @Test func openingAnUnusableHomeThrowsTheCoresReason() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "lestuds-notadir-\(UUID().uuidString)")
        try Data("x".utf8).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        #expect(throws: CoreError.self) { try MobileCore(home: file) {} }
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var value: Int { lock.withLock { count } }
    func bump() { lock.withLock { count += 1 } }
}
