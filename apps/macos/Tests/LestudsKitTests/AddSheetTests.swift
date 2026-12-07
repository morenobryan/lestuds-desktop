// The Add sheet: decoded from Rust's own frame, with the wire shapes of its commands.
import Testing

@testable import LestudsKit

@Suite struct AddSheetTests {
    @Test func theSheetDecodesWithAFilledPreview() throws {
        let (state, _) = try Fixture.state("add-sheet")
        let sheet = try #require(state.add)
        #expect(sheet.heading == "Add")
        #expect(sheet.link.text.hasPrefix("http://127.0.0.1:8080/shape"))
        #expect(sheet.title.text == "The Shape of the Moment")
        #expect(sheet.description.text == "Why the bench ranks by the moment.")
        #expect(sheet.status?.text == "Filled in from the page")
        #expect(sheet.status?.busy == false)
        #expect(sheet.medium == .article)
        #expect(sheet.mediums.map(\.medium) == [.article, .paper, .video, .book, .project, .course, .podcast])
        #expect(sheet.mediums.map(\.label) == ["Article", "Paper", "Video", "Book", "Project", "Course", "Podcast"])
        #expect(!sheet.length.text.isEmpty)
        #expect(sheet.lane == nil)
        #expect(sheet.lanes.first?.name == "Inbox")
        #expect(sheet.lanes.first?.id == nil)
        #expect(sheet.lanes.contains { $0.name == "Study" && $0.id != nil && $0.colour != nil })
        #expect(sheet.addLabel == "Add")
        #expect(sheet.cancelLabel == "Cancel")
    }

    @Test func theLinkTakesFocusFirst() throws {
        let (state, _) = try Fixture.state("add-sheet")
        #expect(state.focus == .add(.link))
        #expect(state.focus?.addField == .link)
    }

    @Test func theTitleBarOffersAnAddButtonInsteadOfAUrlField() throws {
        let (state, _) = try Fixture.state("bench")
        let strip = try #require(state.capture)
        #expect(strip.addLabel == "Add")
        #expect(!strip.addHelp.isEmpty)
        #expect(strip.extractLabel == "Extract")
    }

    @Test func addCommandsEncodeForRust() {
        #expect(Command.openAdd.json == #"{"type":"openAdd"}"#)
        #expect(Command.closeAdd.json == #"{"type":"closeAdd"}"#)
        #expect(Command.submitAdd.json == #"{"type":"submitAdd"}"#)
        #expect(Command.setAddKind(.book).json == #"{"medium":"book","type":"setAddKind"}"#)
        #expect(Command.setAddLane(nil).json == #"{"section":null,"type":"setAddLane"}"#)
        #expect(
            Command.setText(field: .add(.description), text: "why").json
                == #"{"field":{"field":"description","type":"add"},"text":"why","type":"setText"}"#)
        #expect(
            Command.endEdit(.add(.link)).json
                == #"{"field":{"field":"link","type":"add"},"type":"endEdit"}"#)
    }
}
