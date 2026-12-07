// The estimate edit: the Length menu and the sheet decode from Rust's own frames, and the
// sheet's fields and commands have the wire shapes Rust expects.
import Foundation
import Testing

@testable import LestudsKit

@Suite struct EstimateTests {
    @Test func theBenchAndInboxCarryTheLengthMenu() throws {
        let bench = try #require(try Fixture.state("bench").0.bench)
        let menu = try #require(bench.estimates)
        #expect(menu.presets.map(\.minutes) == [15, 30, 45, 60, 120])
        #expect(menu.presets.map(\.label) == ["15 min", "30 min", "45 min", "60 min", "2 h"])
        #expect(menu.editLabel == "Edit estimate…")
        #expect(menu.clearLabel == "Clear estimate")
        #expect(bench.board.contains { $0.estMinutes != nil })
        let inbox = try #require(try Fixture.state("inbox").0.inbox)
        #expect(inbox.estimates == menu)
        // A row shows a dash exactly when it has no estimate.
        #expect(inbox.rows.allSatisfy { ($0.estMinutes == nil) == ($0.length == "—") })
    }

    @Test func theSheetDecodesWithItsErrorAndTakesFocus() throws {
        let (state, _) = try Fixture.state("estimate-sheet")
        let sheet = try #require(state.estimate)
        #expect(sheet.heading == "Estimate")
        #expect(sheet.itemTitle == "A long video")
        #expect(sheet.field.text == "soon")
        #expect(sheet.error == "Use minutes, like 45 or 1h30.")
        #expect(sheet.saving == false)
        #expect(sheet.saveLabel == "Save")
        #expect(sheet.cancelLabel == "Cancel")
        #expect(state.focus == .estimate)
    }

    @Test func theCommandsEncodeForRust() throws {
        let id = Uid(raw: "11111111-1111-4111-8111-111111111111")
        func wire(_ command: Command) throws -> [String: Any] {
            let data = try JSONEncoder().encode(command)
            return try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        }
        let preset = try wire(.setItemEstimate(id: id, minutes: 45))
        #expect(preset["type"] as? String == "setItemEstimate")
        #expect(preset["minutes"] as? Int == 45)
        let clear = try wire(.setItemEstimate(id: id, minutes: nil))
        #expect(clear["minutes"] is NSNull)
        #expect(try wire(.openEstimate(id))["type"] as? String == "openEstimate")
        let text = try wire(.setText(field: .estimate, text: "1h30"))
        #expect((text["field"] as? [String: Any])?["type"] as? String == "estimate")
    }

    @Test func returnInTheSheetFieldIsLeftToTheField() {
        // Plain Return reaches the native field's onSubmit; Escape is Rust's.
        #expect(KeyMap.forward(KeyEventInfo(key: "escape"), editing: .estimate))
        #expect(!KeyMap.forward(KeyEventInfo(key: "enter"), editing: .estimate))
    }
}
