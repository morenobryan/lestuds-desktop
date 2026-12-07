import Testing

@testable import LestudsKit

@Suite struct DetailViewTests {
    @Test func breakpointAndGaps() {
        #expect(!DetailLayout.isWide(899))
        #expect(DetailLayout.isWide(900))
        #expect(DetailLayout.gap(wide: true) == 48)
        #expect(DetailLayout.gap(wide: false) == 20)
    }

    @Test func fixtureHasNoBannersAndOneActiveField() throws {
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(DetailLayout.banners(detail).isEmpty)
        // The notes field is active; the Estimate field follows it.
        #expect(detail.card?.fields.map(\.active) == [true, false])
        #expect(detail.card?.fields.last?.label == "Estimate")
    }

    @Test func bannersAppearInOrder() throws {
        let base = try #require(try Fixture.state("detail").0.detail)
        let detail = DetailState(
            id: base.id, backLabel: base.backLabel, openExternalLabel: base.openExternalLabel,
            markConsumedLabel: base.markConsumedLabel, doneLabel: base.doneLabel,
            title: base.title, medium: base.medium, metaLine: base.metaLine, byline: base.byline,
            actions: base.actions, metadata: base.metadata,
            card: base.card, error: "a", notice: "b", noticeTone: .notice, globalError: "c", hints: base.hints,
            delete: base.delete, openExternalHint: base.openExternalHint,
            markConsumedHint: base.markConsumedHint, doneHint: base.doneHint,
            deleteHint: base.deleteHint, keysLive: base.keysLive)
        let banners = DetailLayout.banners(detail)
        #expect(banners.map(\.text) == ["a", "b", "c"])
        #expect(banners.map(\.tone) == [.error, .notice, .error])
    }

    @Test func labelsComeFromState() throws {
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(detail.backLabel == "← Bench")
        #expect(detail.openExternalLabel == "Open externally")
        #expect(detail.markConsumedLabel == "Mark watched")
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
