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
        #expect(cards[0].length != nil)
        #expect(cards[0].accept == HintState(key: "a", action: "accept"))
        #expect(cards[0].destructive == false)
        #expect(cards[0].links.first?.url == "https://example.test/p")
        if case .suggestion = cards[0].target {} else { Issue.record("wrong target") }
    }

    @Test func verdictsTabShowsVerdictCardsWithDismiss() throws {
        let (state, _) = try Fixture.state("review-verdicts")
        let review = try #require(state.review)
        let cards = reviewCards(review)
        #expect(cards.first?.rejectLabel == "Dismiss")
        #expect(cards.first?.length == nil)
        #expect(cards.first?.destructive == true)
        #expect(cards.first?.reject == HintState(key: "r", action: "dismiss"))
        if case .verdict = cards[0].target {} else { Issue.record("wrong target") }
    }

    @Test func triggerCaptionPrefersTriggerElseChooseLane() throws {
        let (state, _) = try Fixture.state("review")
        let review = try #require(state.review)
        #expect(review.trigger == nil)
        #expect(reviewTriggerCaption(review) == review.chooseLaneCaption)
        let with = ReviewState(
            heading: "",
            columns: ReviewColumnsState(title: "", lane: "", kind: "", length: nil, from: "", decision: ""), refreshLabel: "", auditLabel: "", openLabel: "",
            suggestionsTabLabel: "", verdictsTabLabel: "", tab: .suggestions, pendingLine: "",
            filters: [], trigger: ReviewTriggerState(caption: "For AI:", explanation: "Explains"),
            chooseLaneCaption: "Choose", error: nil, notice: nil, noticeTone: .info, run: nil, suggestions: [],
            verdicts: [], emptyMessage: nil, hints: [])
        #expect(reviewTriggerCaption(with) == "For AI:")
    }

    @Test func copyComesFromState() throws {
        let (state, _) = try Fixture.state("review")
        let review = try #require(state.review)
        #expect(review.heading == "Review")
        #expect(review.columns.decision == "Decision")
        #expect(review.columns.length == "Length")
        #expect(review.refreshLabel == "Find new items")
        #expect(review.auditLabel == "Check for outdated")
        #expect(review.openLabel == "Open")
        #expect(review.suggestions[0].links[0].text == "Proposal: https://example.test/p")
    }

    @Test func segmentConstantsAreTheLighterSet() {
        #expect(SegSize.small.trackRadius == Radius.lg)
        #expect(SegSize.small.height == 28)
        #expect(SegSize.small.minWidth == 36)
        #expect(SegSize.small.horizontalPadding == 10)
        #expect(SegSize.small.labelSize == 13)
        #expect(SegSize.small.labelLine == 18)
        #expect(SegSize.regular.trackRadius == Radius.lg)
        #expect(SegSize.regular.height == 28)
        #expect(SegSize.regular.minWidth == 56)
        #expect(SegSize.regular.horizontalPadding == 12)
    }

    @Test func columnsDropFromThenKindThenLength() {
        #expect(ReviewLayout.forWidth(1300).showsFrom)
        #expect(!ReviewLayout.forWidth(1100).showsFrom && ReviewLayout.forWidth(1100).showsKind)
        #expect(!ReviewLayout.forWidth(900).showsKind && ReviewLayout.forWidth(900).showsLength)
        #expect(!ReviewLayout.forWidth(700).showsLength)
    }

    @Test func noticesReadInTheirToneInk() {
        let p = Palette.dark
        #expect(ReviewStyle.noticeInk(.notice, p) == p.success)
        #expect(ReviewStyle.noticeInk(.info, p) == p.text)
        #expect(ReviewStyle.noticeInk(.error, p) == p.danger)
    }

    @Test func emptyStatePaddingIs24() { #expect(ReviewView.emptyPadding == 24) }
}
