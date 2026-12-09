import Foundation
import Testing

@testable import LestudsKit

@Suite struct ReaderBlockMapTests {
    private func para(_ n: Int) -> BlockState { .paragraph([.text(String(repeating: "a", count: n))]) }

    @Test func weightsFollowTextLengthWithAFloorForEmptyBlocks() {
        let map = ReaderBlockMap([para(100), .rule, para(300)])
        #expect(map.count == 3)
        #expect(map.weight(of: 0) > 100)
        #expect(map.weight(of: 1) > 0)
        #expect(map.weight(of: 2) > map.weight(of: 0))
    }

    @Test func progressIsMonotoneAndSpansZeroToOne() {
        let map = ReaderBlockMap((0..<50).map { para(40 + $0 * 7) })
        #expect(map.progress(index: 0, within: 0) == 0)
        var last = -1.0
        for i in 0..<50 {
            let p = map.progress(index: i, within: 0.5)
            #expect(p > last)
            last = p
        }
        #expect(map.progress(index: 49, within: 1) == 1)
    }

    @Test func locateInvertsProgress() {
        let map = ReaderBlockMap((0..<200).map { para(20 + ($0 * 13) % 400) })
        for i in stride(from: 0, to: 200, by: 17) {
            let fraction = map.progress(index: i, within: 0)
            let found = map.locate(fraction: fraction)
            #expect(found.index == i)
            #expect(found.within < 0.001)
        }
        let mid = map.locate(fraction: 0.5)
        #expect(abs(map.progress(index: mid.index, within: mid.within) - 0.5) < 1e-9)
    }

    @Test func locateClampsAndSurvivesBadInput() {
        let map = ReaderBlockMap([para(10), para(10)])
        #expect(map.locate(fraction: -1).index == 0)
        #expect(map.locate(fraction: 7).index == 1)
        #expect(map.locate(fraction: .nan).index == 0)
        let empty = ReaderBlockMap([])
        #expect(empty.locate(fraction: 0.5).index == 0)
        #expect(empty.progress(index: 0, within: 0.5) == 0)
    }

    @Test func nestedBlocksCountTheirText() {
        let list = BlockState.list(ordered: false, items: [[para(500)], [para(500)]])
        let map = ReaderBlockMap([para(10), list])
        #expect(map.weight(of: 1) > 900)
    }
}

@Suite struct ReaderBlockScrollTests {
    private func metrics(_ offset: CGFloat, content: CGFloat = 20000, container: CGFloat = 500) -> ScrollMetrics {
        ScrollMetrics(offset: offset, content: content, container: container)
    }
    private func map() -> ReaderBlockMap {
        ReaderBlockMap((0..<100).map { _ in .paragraph([.text(String(repeating: "a", count: 200))]) })
    }

    @Test func restoreScrollsToTheBlockForTheStoredFraction() {
        var scroll = ReaderScroll()
        scroll.setBlockMap(map())
        _ = scroll.setBodyLoaded(true)
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.update(metrics(0)) == .scrollToBlock(50))
    }

    @Test func theRestoreLandingIsNotReportedButLaterScrollingIs() {
        var scroll = ReaderScroll()
        scroll.setBlockMap(map())
        _ = scroll.setBodyLoaded(true)
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        _ = scroll.update(metrics(0))
        // Transient geometry before the scroll lands.
        #expect(scroll.topBlock(index: 0, within: 0.2) == nil)
        // Landing on the restored block.
        #expect(scroll.topBlock(index: 50, within: 0) == nil)
        guard case .report(let f)? = scroll.topBlock(index: 51, within: 0.5) else {
            Issue.record("expected a report")
            return
        }
        #expect(abs(f - 0.515) < 1e-9)
    }

    @Test func noReportsWhileARestoreIsPending() {
        var scroll = ReaderScroll()
        scroll.setBlockMap(map())
        scroll.receive(RestoreState(token: 1, fraction: 0.5))
        #expect(scroll.topBlock(index: 0, within: 0.3) == nil)
    }

    @Test func geometryOffsetsNeverReportWithABlockMapUntilTheBottom() {
        var scroll = ReaderScroll()
        scroll.setBlockMap(map())
        _ = scroll.setBodyLoaded(true)
        #expect(scroll.update(metrics(0)) == nil)
        #expect(scroll.update(metrics(1000)) == nil)
    }

    @Test func reachingTheBottomReportsFullProgress() {
        var scroll = ReaderScroll()
        scroll.setBlockMap(map())
        _ = scroll.setBodyLoaded(true)
        _ = scroll.update(metrics(0))
        #expect(scroll.update(metrics(19500)) == .report(1))
    }

    @Test func aRestoreToTheTopNeedsNoScroll() {
        var scroll = ReaderScroll()
        scroll.setBlockMap(map())
        _ = scroll.setBodyLoaded(true)
        scroll.receive(RestoreState(token: 1, fraction: 0))
        #expect(scroll.update(metrics(0)) == nil)
        #expect(!scroll.isRestorePending)
    }
}
