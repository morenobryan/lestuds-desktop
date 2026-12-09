import Foundation
import Testing

@testable import LestudsKit

/// How long the main thread spends turning the largest realistic pushes into state, through
/// the real `AppStore.receive` path (JSON decode, reader body bookkeeping, state assignment).
/// SwiftUI body evaluation is not covered here; `LESTUDS_PERF_LOG=1` in the app measures that.
///
/// The pushes are synthesised from the fixtures (3,000 Library rows; a reader with 500 blocks),
/// and, when `LESTUDS_PERF_PUSHES=<dir>` points at the Rust harness's dump
/// (`LESTUDS_PERF_DUMP`), the real ones are measured too. Run in release for honest numbers:
/// `swift test -c release --filter PerfDecodeTests` (needs `-Xswiftc -enable-testing`).
/// Set `LESTUDS_PERF_ENFORCE=1` to fail above 50 ms per push; by default only a very loose
/// bound applies, since a debug build decodes several times slower.
@MainActor
@Suite(.serialized) struct PerfDecodeTests {
    private static let rounds = 15

    private func fixtureObject(_ name: String) throws -> [String: Any] {
        let url = try #require(
            Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        let object = try JSONSerialization.jsonObject(with: Data(contentsOf: url))
        return try #require(object as? [String: Any])
    }

    private func text(_ object: [String: Any]) throws -> String {
        String(decoding: try JSONSerialization.data(withJSONObject: object), as: UTF8.self)
    }

    private func libraryPush(rows count: Int) throws -> String {
        var push = try fixtureObject("library")
        var state = try #require(push["state"] as? [String: Any])
        var library = try #require(state["library"] as? [String: Any])
        let rows = try #require(library["rows"] as? [[String: Any]])
        let template = try #require(rows.first)
        library["rows"] = (0..<count).map { index -> [String: Any] in
            var row = template
            row["id"] = String(format: "00000000-0000-4000-8000-%012d", index)
            row["title"] = "A library item with a realistic title number \(index)"
            row["selected"] = index == 0
            return row
        }
        state["library"] = library
        push["state"] = state
        return try text(push)
    }

    private func readerPush(blocks count: Int) throws -> String {
        var push = try fixtureObject("reader")
        var state = try #require(push["state"] as? [String: Any])
        var reader = try #require(state["reader"] as? [String: Any])
        let blocks = try #require(reader["blocks"] as? [[String: Any]])
        let template = try #require(blocks.first)
        reader["blocks"] = (0..<count).map { index -> [String: Any] in
            var block = template
            block["children"] = [
                ["type": "text", "value": "Paragraph \(index) carries a sentence of ordinary length for the reader to lay out. "],
                ["type": "emphasis", "children": [["type": "text", "value": "Emphasis and"]]],
                [
                    "type": "link", "href": "https://example.test/\(index)",
                    "children": [["type": "text", "value": " a link to somewhere."]],
                ],
            ]
            return block
        }
        state["reader"] = reader
        push["state"] = state
        return try text(push)
    }

    /// Time `rounds` receives of `json` on a fresh store each round; returns sorted milliseconds.
    private func time(_ json: String) -> [Double] {
        let clock = ContinuousClock()
        var samples: [Double] = []
        for _ in 0..<Self.rounds {
            let store = AppStore(bridge: NullBridge())
            let elapsed = clock.measure { store.receive([json]) }
            #expect(store.droppedPushes == 0)
            let parts = elapsed.components
            samples.append(Double(parts.seconds) * 1000 + Double(parts.attoseconds) / 1e15)
        }
        return samples.sorted()
    }

    private func report(_ name: String, _ json: String, samples: [Double]) {
        let p50 = samples[samples.count / 2]
        let p95 = samples[Int(Double(samples.count - 1) * 0.95)]
        print(
            "PERF swift decode+apply \(name): \(json.utf8.count) B  p50 \(String(format: "%.1f", p50)) ms  "
                + "p95 \(String(format: "%.1f", p95)) ms  max \(String(format: "%.1f", samples.last ?? 0)) ms")
        let limit = ProcessInfo.processInfo.environment["LESTUDS_PERF_ENFORCE"] == nil ? 2000.0 : 50.0
        #expect(p95 < limit, "\(name) took \(p95) ms at p95")
    }

    @Test func libraryWith3000RowsDecodesAndApplies() throws {
        let json = try libraryPush(rows: 3000)
        report("library 3,000 rows", json, samples: time(json))
    }

    @Test func readerWith500BlocksDecodesAndApplies() throws {
        let json = try readerPush(blocks: 500)
        report("reader 500 blocks", json, samples: time(json))
    }

    @Test func realPushesFromTheRustHarness() throws {
        guard let dir = ProcessInfo.processInfo.environment["LESTUDS_PERF_PUSHES"] else { return }
        for name in ["library", "library-all", "reader", "bench", "inbox", "palette"] {
            let url = URL(fileURLWithPath: dir).appendingPathComponent("\(name).json")
            guard let data = try? Data(contentsOf: url) else { continue }
            // The harness dumps the decoded frame; wrap it back into a push envelope.
            let frame = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
            let json = try text(frame)
            report("real \(name)", json, samples: time(json))
        }
    }
}

private struct NullBridge: CoreBridge {
    func send(_ json: String) {}
}
