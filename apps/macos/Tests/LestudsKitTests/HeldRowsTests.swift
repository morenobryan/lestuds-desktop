import AppKit
import Foundation
import Testing

@testable import LestudsKit

@MainActor @Suite struct HeldRowsTests {
    private func fixtureText(_ name: String) throws -> String {
        try String(
            contentsOf: #require(
                Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures")),
            encoding: .utf8)
    }

    /// A fixture as a push for `screen` under `key`: rows carry no cursor state, `omit` leaves
    /// them out, and `cursor` is laid beside them.
    private func push(
        _ name: String, screen: String, rowsField: String = "rows", key: String, omit: Bool = false,
        cursorField: String, cursor: Int?
    ) throws -> String {
        var json = try #require(
            JSONSerialization.jsonObject(with: Data(fixtureText(name).utf8)) as? [String: Any])
        var state = try #require(json["state"] as? [String: Any])
        var list = try #require(state[screen] as? [String: Any])
        var rows = try #require(list[rowsField] as? [[String: Any]])
        let ids = rows.map { $0["id"] as? String }
        for index in rows.indices {
            rows[index]["selected"] = false
            rows[index]["delete"] = NSNull()
            rows[index]["deleteHint"] = NSNull()
        }
        list[rowsField] = omit ? [] : rows
        list["rowsKey"] = key
        list[cursorField] = cursor.map { ids[$0] as Any } ?? NSNull()
        state[screen] = list
        json["state"] = state
        return String(decoding: try JSONSerialization.data(withJSONObject: json), as: UTF8.self)
    }

    private func makeStore() -> AppStore {
        AppStore(
            bridge: FakeBridge(), pasteboard: NSPasteboard(name: NSPasteboard.Name("lestuds.test.\(UUID())")),
            openURL: { _ in })
    }

    @Test func aLibraryPushWithoutRowsIsFilledFromTheHeldRowsAndKeepsItsSelection() throws {
        let store = makeStore()
        store.receive([
            try push("library", screen: "library", key: "k1", cursorField: "selectedId", cursor: 0),
            try push("library", screen: "library", key: "k1", omit: true, cursorField: "selectedId", cursor: 1),
        ])
        let rows = try #require(store.state?.library?.rows)
        #expect(rows.count == 2)
        #expect(rows.map(\.selected) == [false, true])
        #expect(store.droppedPushes == 0)
    }

    @Test func aKeyTheStoreDoesNotHoldIsReportedAndLeavesNoStaleRows() throws {
        let store = makeStore()
        var drops: [String] = []
        store.onDrop = { drops.append($0) }
        store.receive([
            try push("library", screen: "library", key: "k1", cursorField: "selectedId", cursor: 0),
            try push("library", screen: "library", key: "k2", omit: true, cursorField: "selectedId", cursor: 0),
        ])
        #expect(store.state?.library?.rows.isEmpty == true)
        #expect(drops == ["library rows missing for their key"])
    }

    @Test func anEmptyKeyClearsWhatIsHeld() throws {
        let store = makeStore()
        var drops: [String] = []
        store.onDrop = { drops.append($0) }
        store.receive([
            try push("library", screen: "library", key: "k1", cursorField: "selectedId", cursor: 0),
            try push("library", screen: "library", key: "", omit: true, cursorField: "selectedId", cursor: nil),
            try push("library", screen: "library", key: "k1", omit: true, cursorField: "selectedId", cursor: 0),
        ])
        #expect(drops == ["library rows missing for their key"])
    }

    @Test func heldRowsSurviveAVisitToAnotherScreen() throws {
        let store = makeStore()
        store.receive([
            try push("library", screen: "library", key: "k1", cursorField: "selectedId", cursor: 0),
            try fixtureText("bench"),
            try push("library", screen: "library", key: "k1", omit: true, cursorField: "selectedId", cursor: 1),
        ])
        #expect(store.state?.library?.rows.count == 2)
        #expect(store.droppedPushes == 0)
    }

    @Test func anInboxCursorBringsItsSelectionAndDeleteControlsBack() throws {
        let store = makeStore()
        let first = try push("inbox", screen: "inbox", key: "i1", cursorField: "cursorId", cursor: 0)
        let json = try #require(JSONSerialization.jsonObject(with: Data(first.utf8)) as? [String: Any])
        var state = try #require(json["state"] as? [String: Any])
        var inbox = try #require(state["inbox"] as? [String: Any])
        inbox["cursorDelete"] = ["label": "Delete…", "armed": false, "confirmLine": NSNull()]
        inbox["cursorDeleteHint"] = ["key": "⌫", "action": "delete"]
        state["inbox"] = inbox
        var wrapped = json
        wrapped["state"] = state
        let text = String(decoding: try JSONSerialization.data(withJSONObject: wrapped), as: UTF8.self)
        store.receive([text])
        let row = try #require(store.state?.inbox?.rows.first)
        #expect(row.selected == !row.inBatch)
        #expect(row.delete?.label == "Delete…")
        #expect(row.deleteHint?.key == "⌫")
    }

    @Test func aBenchBoardIsFilledToo() throws {
        let store = makeStore()
        store.receive([
            try push("bench", screen: "bench", rowsField: "board", key: "b1", cursorField: "selectedId", cursor: 0),
            try push("bench", screen: "bench", rowsField: "board", key: "b1", omit: true, cursorField: "selectedId", cursor: 0),
        ])
        let board = try #require(store.state?.bench?.board)
        #expect(!board.isEmpty)
        #expect(board.first?.selected == true)
    }
}

@Suite struct RowPushCoalescingTests {
    private let plain = #"{"kind":"state","coalesce":true,"state":{"n":1},"effects":[]}"#
    private let plain2 = #"{"kind":"state","coalesce":true,"state":{"n":2},"effects":[]}"#
    private let withRows = #"{"kind":"state","coalesce":false,"state":{"library":{"rowsKey":"k1"}},"effects":[]}"#

    @Test func aPushCarryingRowsIsNeverCoalescedAway() {
        let buffer = PushBuffer()
        _ = buffer.push(plain)
        _ = buffer.push(withRows)
        _ = buffer.push(plain2)
        #expect(buffer.drain() == [plain, withRows, plain2])
    }

    @Test func rowlessCursorPushesBehindOneStillCollapse() {
        let buffer = PushBuffer()
        _ = buffer.push(withRows)
        _ = buffer.push(plain)
        _ = buffer.push(plain2)
        #expect(buffer.drain() == [withRows, plain2])
    }
}
