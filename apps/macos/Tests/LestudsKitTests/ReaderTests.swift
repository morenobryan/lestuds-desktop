import CoreGraphics
import Foundation
import Testing

@testable import LestudsKit

@Suite struct ReaderTests {
    private func metrics(_ offset: CGFloat, content: CGFloat = 2000, container: CGFloat = 500) -> ScrollMetrics {
        ScrollMetrics(offset: offset, content: content, container: container)
    }

    @Test func fractionIsClampedAndNilWhenNotScrollable() {
        #expect(metrics(750).fraction == 0.5)
        #expect(metrics(-20).fraction == 0)
        #expect(metrics(9999).fraction == 1)
        #expect(metrics(0, content: 400).fraction == nil)
        #expect(metrics(.nan).fraction == nil)
    }

    @Test func restoresOncePerToken() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 3, fraction: 0.5))
        #expect(scroll.update(metrics(0)) == .scrollTo(750))
        scroll.receive(RestoreState(token: 3, fraction: 0.5))
        #expect(!scroll.isRestorePending)
        #expect(scroll.update(metrics(10)) == nil)
        scroll.receive(RestoreState(token: 4, fraction: 1))
        #expect(scroll.update(metrics(10)) == .scrollTo(1500))
    }

    @Test func givesUpAfterTwoUnscrollablePasses() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.update(.zero) == nil)
        #expect(scroll.isRestorePending)
        #expect(scroll.update(metrics(0, content: 100)) == nil)
        #expect(!scroll.isRestorePending)
        #expect(scroll.update(metrics(0)) == nil)
    }

    @Test func reportsOnlyWhileUserDriven() {
        var scroll = ReaderScroll()
        #expect(scroll.update(metrics(500)) == nil)
        #expect(scroll.phase(userDriven: true) == nil)
        #expect(scroll.update(metrics(750)) == .report(0.5))
        #expect(scroll.phase(userDriven: false) == .report(0.5))
        #expect(scroll.update(metrics(900)) == nil)
    }

    @Test func linksAreAbsoluteHttpOnly() {
        #expect(ReaderInline.safeURL("https://example.test/a") != nil)
        #expect(ReaderInline.safeURL("HTTP://example.test") != nil)
        #expect(ReaderInline.safeURL("javascript:alert(1)") == nil)
        #expect(ReaderInline.safeURL("/relative") == nil)
        #expect(ReaderInline.safeURL("file:///etc/passwd") == nil)
    }

    @Test func inlineStylingAndLinks() throws {
        let style = ReaderStyle(points: 17, line: 27)
        let text = ReaderInline.attributed(
            [
                .text("a "), .emphasis([.text("em")]), .strong([.text("st")]), .code("c"),
                .link(children: [.text("ok")], href: "https://x.test"),
                .link(children: [.text("bad")], href: "javascript:x"),
            ], style: style, palette: .light)
        #expect(String(text.characters) == "a emstcokbad")
        let links = text.runs.compactMap(\.link)
        #expect(links == [URL(string: "https://x.test")!])
        #expect(text.runs.allSatisfy { $0.font != nil })
    }

    @Test func listMarkers() {
        #expect(ListMarker.prefix(ordered: true, index: 1) == "2. ")
        #expect(ListMarker.prefix(ordered: false, index: 4) == "• ")
    }

    @Test func readerFixtureHasWhatTheScreenShows() throws {
        let (state, _) = try Fixture.state("reader")
        let reader = try #require(state.reader)
        #expect(reader.keyLines.count == 3)
        #expect(reader.fontOptions.map(\.value) == ["s", "m", "l"])
    }
}
