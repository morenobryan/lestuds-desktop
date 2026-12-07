// The capture field's kind menu: Rust offers every medium, defaults to Article, and the
// command carries the choice back.
import Testing

@testable import LestudsKit

@Suite struct CaptureMediumTests {
    @Test func theStripOffersEveryMediumAndDefaultsToArticle() throws {
        let (state, _) = try Fixture.state("inbox")
        let strip = try #require(state.capture)
        #expect(strip.medium == .article)
        #expect(strip.mediums.map(\.medium) == [.article, .paper, .video, .book, .project])
        #expect(strip.mediums.map(\.label) == ["Article", "Paper", "Video", "Book", "Project"])
        #expect(!strip.mediumHelp.isEmpty)
    }

    @Test func choosingAMediumEncodesForRust() {
        #expect(Command.setCaptureMedium(.book).json == #"{"medium":"book","type":"setCaptureMedium"}"#)
    }
}
