import Foundation
import Testing

@testable import LestudsKit

@Suite struct InboxViewTests {
    /// The per-row File menu hides visually until the row is selected or hovered, but
    /// must stay in the accessibility tree so VoiceOver can reach triage on every row.
    @Test func fileMenuStaysInTheAccessibilityTree() throws {
        let source = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/LestudsKit/Screens/InboxView.swift")
        let text = try String(contentsOf: source, encoding: .utf8)
        #expect(!text.contains("accessibilityHidden"))
    }

    @Test func fixtureRowMapsToWhatIsDisplayed() throws {
        let (state, _) = try Fixture.state("inbox")
        let inbox = try #require(state.inbox)
        #expect(inbox.picker == nil)
        let row = try #require(inbox.rows.first)
        #expect(inbox.rows.count == 1)
        #expect(row.title == "Inboxed")
        #expect(row.mediumCaps == "PROJECT")
        #expect(row.urlLine == "no URL")
        #expect(row.statusLine == "Manual \u{00B7} no estimate")
        #expect(row.inBatch == false)
        #expect(row.selected == true)
        #expect(InboxStyle.checkboxSymbol(inBatch: row.inBatch) == nil)
        #expect(inbox.hints.first == HintState(key: "j/k", action: "move"))
    }

    @Test func triageLabelsComeFromTheFixture() throws {
        let (state, _) = try Fixture.state("inbox")
        let inbox = try #require(state.inbox)
        let lane = try #require(inbox.triageLanes.first)
        #expect(lane.label == "AI")
        #expect(inbox.fileLabel == "File to\u{2026}")
        #expect(lane.name == "AI")
    }

    @Test func tapsCarryTheLaneName() throws {
        let (state, _) = try Fixture.state("inbox")
        let inbox = try #require(state.inbox)
        let row = try #require(inbox.rows.first)
        let lane = try #require(inbox.triageLanes.first)
        #expect(
            try InboxStyle.triageItem(row, lane).encoded()
                == Command.triageItem(id: row.id, section: "AI").encoded())
        let picked = PickerLaneState(id: Uid(raw: "lane-id"), name: "AI", highlighted: true)
        #expect(
            try InboxStyle.triageBatch(picked).encoded() == Command.triageBatch(section: "AI").encoded())
        // A lane's id must never be the payload.
        #expect(
            try InboxStyle.triageBatch(picked).encoded() != Command.triageBatch(section: "lane-id").encoded())
    }

    @Test func checkboxAndPickerGlyphs() {
        #expect(InboxStyle.checkboxSymbol(inBatch: true) == "checkmark")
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
