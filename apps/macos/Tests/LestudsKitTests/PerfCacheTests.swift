import AppKit
import Foundation
import Testing

@testable import LestudsKit

@MainActor
@Suite struct PerfCacheTests {
    @Test func laneSwatchIsCachedPerColourAndSize() {
        let a = NSImage.laneSwatch(hex: 0x12_3456)
        #expect(a === NSImage.laneSwatch(hex: 0x12_3456))
        #expect(a !== NSImage.laneSwatch(hex: 0x65_4321))
        #expect(a !== NSImage.laneSwatch(hex: 0x12_3456, size: 14))
        #expect(!a.isTemplate)
    }

    @Test func attributedMemoMatchesFreshBuild() {
        let style = ReaderStyle(points: 17, line: 28, imagePrefix: "[", imageSuffix: "]")
        let inlines: [InlineState] = [.text("hello "), .strong([.text("world")])]
        let p = Palette.light
        let fresh = ReaderInline.attributed(inlines, style: style, palette: p)
        let first = ReaderInline.cachedAttributed(inlines, style: style, palette: p)
        let second = ReaderInline.cachedAttributed(inlines, style: style, palette: p)
        #expect(first == fresh)
        #expect(second == fresh)
    }

    @Test func blockViewEqualityTracksContentAndStyle() {
        let style = ReaderStyle(points: 17, line: 28, imagePrefix: "", imageSuffix: "")
        let a = BlockView(block: .paragraph([.text("x")]), style: style)
        #expect(a == BlockView(block: .paragraph([.text("x")]), style: style))
        #expect(a != BlockView(block: .paragraph([.text("y")]), style: style))
    }
}
