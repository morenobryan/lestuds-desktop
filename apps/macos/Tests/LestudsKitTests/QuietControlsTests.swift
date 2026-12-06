// The quieter controls: key-chip contrast, the shortcut sheet's data and layout, and the
// window minimum.
import Foundation
import Testing

@testable import LestudsKit

@Suite struct QuietControlsTests {
    /// WCAG relative luminance of a 0xRRGGBB colour.
    static func luminance(_ hex: UInt32) -> Double {
        func channel(_ shift: UInt32) -> Double {
            let c = Double((hex >> shift) & 0xFF) / 255
            return c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        let (hi, lo) = (max(luminance(a), luminance(b)), min(luminance(a), luminance(b)))
        return (hi + 0.05) / (lo + 0.05)
    }

    @Test func keyChipTextMeetsFourAndAHalfOnEveryFill() {
        for p in [Palette.light, Palette.dark] {
            for fill in [p.inset0, p.inset1, p.card, p.selected, p.raised] {
                #expect(Self.contrast(p.text, fill) >= 4.5)
            }
            #expect(Self.contrast(p.keyOnAccentText, p.keyOnAccent) >= 4.5)
        }
    }

    @Test func shortcutColumnsBalanceAndKeepEveryGroup() throws {
        let (state, _) = try Fixture.state("shortcuts")
        let sheet = try #require(state.shortcuts)
        for count in [2, 3] {
            let columns = ShortcutsView.columns(sheet.groups, count: count)
            #expect(columns.count == count)
            #expect(columns.flatMap { $0 }.map(\.title).sorted() == sheet.groups.map(\.title).sorted())
            let heights = columns.map { $0.reduce(0) { $0 + ShortcutsView.weight($1) } }
            let total = sheet.groups.reduce(0) { $0 + ShortcutsView.weight($1) }
            let tallestGroup = sheet.groups.map(ShortcutsView.weight).max() ?? 0
            #expect((heights.max() ?? 0) <= (total + count - 1) / count + tallestGroup / 2)
        }
    }

    @Test func theLastGroupLandsInAShortColumn() throws {
        func group(_ title: String, _ rows: Int) -> ShortcutGroupState {
            ShortcutGroupState(
                title: title, rows: (0..<rows).map { ShortcutRowState(keys: "\($0)", action: "a") })
        }
        // The real shape: 4, 11, 5, 5, 6, 7 and 4 rows, Detail being the 7.
        let groups = [
            group("Anywhere", 4), group("Bench", 11), group("Inbox", 5), group("Reader", 5),
            group("Review", 6), group("Detail", 7), group("Search", 4),
        ]
        let columns = ShortcutsView.columns(groups, count: 3)
        let heights = columns.map { $0.reduce(0) { $0 + ShortcutsView.weight($1) } }
        #expect(heights.max() == 20)
        let detail = try #require(columns.firstIndex { $0.contains { $0.title == "Detail" } })
        #expect(heights[detail] < (heights.max() ?? 0) || heights.filter { $0 == heights.max() }.count > 1)
        #expect(ShortcutsView.columnCount(forWidth: 850) == 3)
        #expect(ShortcutsView.columnCount(forWidth: 600) == 2)
        #expect(ShortcutsView.columnCount(forWidth: 850, height: 540) == 3)
        #expect(ShortcutsView.columnCount(forWidth: 850, height: 300) == 1)
        #expect(BenchView.isCompact(height: 420))
        #expect(!BenchView.isCompact(height: 660))
    }

    @Test func theSheetCommandIsToggleShortcuts() {
        #expect(Command.toggleShortcuts.json == #"{"type":"toggleShortcuts"}"#)
    }

    @Test func theWindowHasAMinimumThatFitsTheNav() {
        #expect(Chrome.minWindowWidth >= 640)
        #expect(Chrome.minWindowHeight >= 480)
    }
}
