import Testing

@testable import LestudsKit

@Suite struct DetailViewTests {
    @Test func breakpointAndGaps() {
        #expect(!DetailLayout.isWide(899))
        #expect(DetailLayout.isWide(900))
        #expect(DetailLayout.gap(wide: true) == 48)
        #expect(DetailLayout.gap(wide: false) == 20)
        #expect(DetailLayout.horizontalPadding(wide: true) == 40)
    }

    @Test func theArtlessCoverIsAShortBand() {
        #expect(DetailLayout.coverHeight <= 64)
    }

    @Test func fixtureHasNoBannersAndOneActiveField() throws {
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(DetailLayout.banners(detail).isEmpty)
        #expect(detail.card?.fields.map(\.active) == [true])
    }

    @Test func bannersAppearInOrder() throws {
        let base = try #require(try Fixture.state("detail").0.detail)
        let detail = DetailState(
            backLabel: base.backLabel, openExternalLabel: base.openExternalLabel,
            markConsumedLabel: base.markConsumedLabel, doneLabel: base.doneLabel,
            title: base.title, medium: base.medium, capsLine: base.capsLine, byline: base.byline,
            actions: base.actions, metadata: base.metadata, coverCaps: base.coverCaps,
            card: base.card, error: "a", notice: "b", noticeTone: .notice, globalError: "c", hint: base.hint)
        let banners = DetailLayout.banners(detail)
        #expect(banners.map(\.text) == ["a", "b", "c"])
        #expect(banners.map(\.tone) == [.error, .notice, .error])
    }

    @Test func labelsComeFromState() throws {
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(detail.backLabel == "← Bench")
        #expect(detail.openExternalLabel == "Open externally")
        #expect(detail.markConsumedLabel == "Mark watched/read")
        #expect(detail.doneLabel == "Mark done")
        #expect(try Fixture.state("detail").0.detailEmpty == nil)
    }

    @Test func blurDoesNotRegressTypedTextToAStaleValue() {
        var model = TextFieldModel(text: "", revision: 3)
        model.text = "typed just now"
        model.adopt(TextValue(text: "", revision: 3), focused: true)
        #expect(model.text == "typed just now")
        model.adopt(TextValue(text: "from rust", revision: 4), focused: true)
        #expect(model.text == "from rust")
        #expect(model.revision == 4)
    }
}
