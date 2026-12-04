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

    @Test func fixtureHasNoBannersAndOneActiveField() throws {
        let detail = try #require(try Fixture.state("detail").0.detail)
        #expect(DetailLayout.banners(detail).isEmpty)
        #expect(detail.card?.fields.map(\.active) == [true])
    }

    @Test func bannersAppearInOrder() throws {
        let base = try #require(try Fixture.state("detail").0.detail)
        let detail = DetailState(
            title: base.title, medium: base.medium, capsLine: base.capsLine, byline: base.byline,
            actions: base.actions, metadata: base.metadata, coverCaps: base.coverCaps,
            card: base.card, error: "a", notice: "b", globalError: "c", hint: base.hint)
        let banners = DetailLayout.banners(detail)
        #expect(banners.map(\.text) == ["a", "b", "c"])
        #expect(banners.map(\.tone) == [.error, .info, .error])
    }
}
