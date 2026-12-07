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
        #expect(row.kind == "Project")
        #expect(row.length == "\u{2014}")
        #expect(row.urlLine == "no URL")
        #expect(["Extracting", "Manual"].contains(row.statusLine))
        #expect(row.failed == false)
        #expect(row.inBatch == false)
        #expect(row.selected == true)
        #expect(row.deleteHint == HintState(key: "\u{232B}", action: "delete"))
        #expect(inbox.fileHint == HintState(key: "t", action: "file to lane"))
        let batch = try #require(try Fixture.state("inbox-batch").0.inbox)
        #expect(batch.fileHint == nil)
        #expect(inbox.countLine == "1 to file")
        #expect(inbox.columns.length == "Length")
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

    @Test func pickerGlyphs() {
        let lane = { (name: String, on: Bool) in PickerLaneState(id: Uid(raw: "x"), name: name, highlighted: on) }
        #expect(InboxStyle.pickerLabel(lane("AI", true)) == "\u{25B8} AI")
        #expect(InboxStyle.pickerLabel(lane("AI", false)) == "  AI")
    }

    @Test func columnsDropKindThenLength() {
        #expect(InboxLayout.forWidth(1300).showsKind && InboxLayout.forWidth(1300).showsLength)
        #expect(InboxLayout.forWidth(1000).showsKind)
        #expect(!InboxLayout.forWidth(900).showsKind && InboxLayout.forWidth(900).showsLength)
        #expect(!InboxLayout.forWidth(700).showsLength)
        #expect(InboxLayout.forWidth(1300).tier.keyOnlyActions == false)
        #expect(InboxLayout.forWidth(1100).tier.keyOnlyActions)
    }

    @Test func mediumColourPerMedium() {
        let p = Palette.light
        #expect(InboxStyle.mediumColour(.book, p) == p.book)
        #expect(InboxStyle.mediumColour(.project, p) == p.project)
    }
}
