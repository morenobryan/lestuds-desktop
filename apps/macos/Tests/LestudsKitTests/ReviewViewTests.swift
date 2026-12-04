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
            heading: "", laneCaps: "", refreshLabel: "", auditLabel: "", openLabel: "",
            suggestionsTabLabel: "", verdictsTabLabel: "", tab: .suggestions, pendingLine: "",
            filters: [], trigger: ReviewTriggerState(caption: "Commands for AI"),
            chooseLaneCaption: "Choose", error: nil, notice: nil, run: nil, suggestions: [],
            verdicts: [], emptyMessage: nil, hint: "")
        #expect(reviewTriggerCaption(with) == "Commands for AI")
    }

    @Test func copyComesFromState() throws {
        let (state, _) = try Fixture.state("review")
        let review = try #require(state.review)
        #expect(review.heading == "Review")
        #expect(review.laneCaps == "LANE")
        #expect(review.refreshLabel == "Refresh")
        #expect(review.auditLabel == "Audit")
        #expect(review.openLabel == "Open")
        #expect(review.suggestions[0].links[0].text == "Proposal: https://example.test/p")
    }

    @Test func smallSegmentConstantsMatchGPUI() {
        #expect(SegSize.small.trackRadius == 18)
        #expect(SegSize.small.height == 30)
        #expect(SegSize.small.minWidth == 40)
        #expect(SegSize.small.horizontalPadding == 12)
        #expect(SegSize.small.labelSize == 13)
        #expect(SegSize.small.labelLine == 18)
        #expect(SegSize.regular.trackRadius == 22)
        #expect(SegSize.regular.height == 36)
        #expect(SegSize.regular.minWidth == 50)
        #expect(SegSize.regular.horizontalPadding == 15)
    }

    @Test func emptyStatePaddingIs24() { #expect(ReviewView.emptyPadding == 24) }
}
