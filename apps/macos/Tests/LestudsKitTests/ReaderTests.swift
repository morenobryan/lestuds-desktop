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

    @Test func aLoadedArticleThatFitsReportsFullProgressOnce() {
        var scroll = ReaderScroll()
        #expect(scroll.setBodyLoaded(true) == nil)
        #expect(scroll.update(metrics(0, content: 400)) == .report(1))
        #expect(scroll.update(metrics(0, content: 410)) == nil)
        #expect(scroll.setBodyLoaded(true) == nil)
    }

    @Test func fitReportWaitsForTheBodyAndForLayout() {
        // Placeholder or error page: fits, but is not an article that was read.
        var placeholder = ReaderScroll()
        #expect(placeholder.update(metrics(0, content: 300)) == nil)
        #expect(placeholder.update(metrics(0, content: 310)) == nil)
        // Loaded but not laid out yet: nothing to report, not even zero content.
        var unlaid = ReaderScroll()
        #expect(unlaid.setBodyLoaded(true) == nil)
        #expect(unlaid.update(.zero) == nil)
        #expect(unlaid.update(metrics(0, content: 0)) == nil)
        // Already loaded when the reader opens, measured first: reports as soon as it is known.
        var measuredFirst = ReaderScroll()
        #expect(measuredFirst.update(metrics(0, content: 300)) == nil)
        #expect(measuredFirst.setBodyLoaded(true) == .report(1))
        // Body arrives while the reader is open: the last metrics are the placeholder's, so
        // nothing reports until the body's own layout pass.
        var late = ReaderScroll()
        #expect(late.setBodyLoaded(false) == nil)
        #expect(late.update(metrics(0, content: 300)) == nil)
        #expect(late.setBodyLoaded(true) == nil)
        #expect(late.update(metrics(0, content: 420)) == .report(1))
        // ...and a long body that loads late restores rather than reporting the fit.
        var longLate = ReaderScroll()
        _ = longLate.setBodyLoaded(false)
        _ = longLate.update(metrics(0, content: 300))
        #expect(longLate.setBodyLoaded(true) == nil)
        #expect(longLate.update(metrics(0)) == nil)
    }

    @Test func aFittingArticleDropsItsRestoreAndReportsButScrollableContentRestores() {
        // Every open carries a restore, and a restore waits for scrollable content. A short
        // article never scrolls, so the restore is dropped and the full read still reports.
        var short = ReaderScroll()
        _ = short.setBodyLoaded(true)
        short.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(short.update(metrics(0, content: 300)) == .report(1))
        #expect(!short.isRestorePending)
        // Content that scrolls restores instead, and never reports the fit.
        var long = ReaderScroll()
        _ = long.setBodyLoaded(true)
        long.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(long.update(metrics(0)) == .scrollTo(750))
        var tall = ReaderScroll()
        _ = tall.setBodyLoaded(true)
        #expect(tall.update(metrics(0)) == nil)
    }

    @Test func restoresOncePerToken() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 3, fraction: 0.5))
        #expect(scroll.update(metrics(0)) == .scrollTo(750))
        scroll.receive(RestoreState(token: 3, fraction: 0.5))
        #expect(!scroll.isRestorePending)
        #expect(scroll.update(metrics(750)) == nil)
        scroll.receive(RestoreState(token: 4, fraction: 1))
        #expect(scroll.update(metrics(10)) == .scrollTo(1500))
    }

    @Test func unscrollablePassesKeepTheRestoreAliveForLateContent() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.update(metrics(0, content: 100)) == nil)
        #expect(scroll.update(metrics(0, content: 100)) == nil)
        #expect(scroll.update(metrics(0, content: 100)) == nil)
        #expect(scroll.isRestorePending)
        // Content measured late: the restore applies, nothing reports 0.
        #expect(scroll.update(metrics(0)) == .scrollTo(750))
        #expect(scroll.update(metrics(750)) == nil)
    }

    @Test func layoutChangesNeverReport() {
        var scroll = ReaderScroll()
        #expect(scroll.update(metrics(0)) == nil)
        #expect(scroll.update(metrics(0, content: 3000)) == nil)
        #expect(scroll.update(metrics(0, content: 3000, container: 600)) == nil)
    }

    @Test func aContentChangeBeforeTheRestoreLandsDoesNotConsumeIt() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.update(metrics(0)) == .scrollTo(750))
        #expect(scroll.update(metrics(0, content: 2400)) == nil)
        #expect(scroll.update(metrics(750, content: 2400)) == nil)
        #expect(scroll.update(metrics(800, content: 2400)) == .report(800.0 / 1900))
    }

    @Test func reportsAnyNonRestoreGeometryChangeWithoutPhase() {
        var scroll = ReaderScroll()
        // Keyboard scrolling arrives as .animating: no phase gate, every offset change reports.
        #expect(scroll.update(metrics(0)) == nil)
        #expect(scroll.update(metrics(750)) == .report(0.5))
        #expect(scroll.update(metrics(1500)) == .report(1))
        #expect(scroll.update(metrics(0, content: 400)) == nil)
    }

    @Test func theRestoreItselfIsNotReported() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.update(metrics(0)) == .scrollTo(750))
        #expect(scroll.update(metrics(750)) == nil)
        #expect(scroll.update(metrics(800)) == .report(800.0 / 1500))
    }

    @Test func transitionalZeroSizeCallbacksDoNotAbandonTheRestore() {
        var scroll = ReaderScroll()
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.update(.zero) == nil)
        #expect(scroll.update(ScrollMetrics(offset: 0, content: 0, container: 500)) == nil)
        #expect(scroll.update(.zero) == nil)
        #expect(scroll.isRestorePending)
        #expect(scroll.update(metrics(0)) == .scrollTo(750))
    }

    @MainActor @Test func throttleFlushesSynchronouslyOnTeardown() async throws {
        var sent: [Double] = []
        let throttle = FrameThrottle(delay: .milliseconds(30)) { sent.append($0) }
        throttle.submit(0.4)
        throttle.flushNow()
        #expect(sent == [0.4])
        throttle.flushNow()
        try await Task.sleep(for: .milliseconds(80))
        #expect(sent == [0.4])
    }

    @Test func inlineStylingAndLinks() throws {
        let style = ReaderStyle(points: 17, line: 27, imagePrefix: "[image: ", imageSuffix: "]")
        let text = ReaderInline.attributed(
            [
                .text("a "), .emphasis([.text("em")]), .strong([.text("st")]), .code("c"),
                .link(children: [.text("ok")], href: "https://x.test"),
                .link(children: [.text("bad")], href: "javascript:x"),
            ], style: style, palette: .light)
        #expect(String(text.characters) == "a emstcokbad")
        // Every parseable href is forwarded to Rust, which decides what opens (R11).
        let links = text.runs.compactMap(\.link)
        #expect(links == [URL(string: "https://x.test")!, URL(string: "javascript:x")!])
        #expect(text.runs.allSatisfy { $0.font != nil })
        let image = ReaderInline.attributed([.image(src: nil, alt: "pic")], style: style, palette: .light)
        #expect(String(image.characters) == "[image: pic]")
    }

    /// Each run sets its own font, so a heading's weight has to be passed down (GPUI: bold).
    @Test func headingRunsStartBold() {
        let style = ReaderStyle(points: 18, line: 27, imagePrefix: "", imageSuffix: "")
        let plain = ReaderInline.attributed([.text("h")], style: style, palette: .light)
        let bold = ReaderInline.attributed([.text("h")], style: style, palette: .light, bold: true)
        #expect(plain.runs.first?.font == .custom(style.body.postScriptName, fixedSize: 18))
        #expect(bold.runs.first?.font == .custom(style.body.with(weight: 600).postScriptName, fixedSize: 18))
    }

    @Test func listMarkers() {
        #expect(ListMarker.prefix(ordered: true, index: 1) == "2. ")
        #expect(ListMarker.prefix(ordered: false, index: 4) == "• ")
    }

    @Test func readerFixtureHasWhatTheScreenShows() throws {
        let (state, _) = try Fixture.state("reader")
        let reader = try #require(state.reader)
        #expect(reader.hints.map(\.key) == ["x", "s", "o", "⌫", "−/+", "[/]", "Esc / ⌘←"])
        #expect(reader.fontOptions.map(\.value) == ["s", "m", "l"])
    }
}
