import Testing

@testable import LestudsKit

@Suite struct InboxViewTests {
    @Test func fixtureMapsToRowsAndButtons() throws {
        let (state, _) = try Fixture.state("inbox")
        let inbox = try #require(state.inbox)
        #expect(inbox.rows.count == 1)
        #expect(inbox.picker == nil)
        let buttons = InboxStyle.triageButtons(inbox.triageLanes)
        #expect(buttons.map(\.label) == ["Triage \u{2192} AI"])
        #expect(buttons.map(\.section) == ["AI"])
    }

    @Test func checkboxAndPickerGlyphs() {
        #expect(InboxStyle.checkboxGlyph(inBatch: true) == "\u{2611}")
        #expect(InboxStyle.checkboxGlyph(inBatch: false) == "\u{2610}")
        let lane = { (name: String, on: Bool) in PickerLaneState(id: Uid(raw: "x"), name: name, highlighted: on) }
        #expect(InboxStyle.pickerLabel(lane("AI", true)) == "\u{25B8} AI")
        #expect(InboxStyle.pickerLabel(lane("AI", false)) == "  AI")
    }

    @Test func mediumColourPerMedium() {
        let p = Palette.light
        #expect(InboxStyle.mediumColour(.book, p) == p.book)
        #expect(InboxStyle.mediumColour(.project, p) == p.project)
    }
}
