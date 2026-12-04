import Testing

@testable import LestudsKit

@Suite struct ReviewViewTests {
    @Test func suggestionsTabShowsSuggestionCards() throws {
        let (state, _) = try Fixture.state("review")
        let review = try #require(state.review)
        let cards = reviewCards(review)
        #expect(cards.count == 1)
        #expect(cards[0].title == "Proposal")
        #expect(cards[0].acceptLabel == "Accept")
        #expect(cards[0].links.first?.url == "https://example.test/p")
        if case .suggestion = cards[0].target {} else { Issue.record("wrong target") }
    }

    @Test func verdictsTabShowsVerdictCardsWithDismiss() throws {
        let (state, _) = try Fixture.state("review-verdicts")
        let review = try #require(state.review)
        let cards = reviewCards(review)
        #expect(cards.first?.rejectLabel == "Dismiss")
        if case .verdict = cards[0].target {} else { Issue.record("wrong target") }
    }

    @Test func triggerCaptionPrefersTriggerElseChooseLane() throws {
        let (state, _) = try Fixture.state("review")
        let review = try #require(state.review)
        #expect(review.trigger == nil)
        #expect(reviewTriggerCaption(review) == review.chooseLaneCaption)
        let with = ReviewState(
            suggestionsTabLabel: "", verdictsTabLabel: "", tab: .suggestions, pendingLine: "",
            filters: [], trigger: ReviewTriggerState(caption: "Commands for AI"),
            chooseLaneCaption: "Choose", error: nil, notice: nil, run: nil, suggestions: [],
            verdicts: [], emptyMessage: nil, hint: "")
        #expect(reviewTriggerCaption(with) == "Commands for AI")
    }
}
