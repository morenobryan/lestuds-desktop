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
        let columns = ShortcutsView.columns(sheet.groups)
        #expect(columns.count == 2)
        #expect(columns.flatMap { $0 }.map(\.title).sorted() == sheet.groups.map(\.title).sorted())
        let rows = columns.map { $0.reduce(0) { $0 + $1.rows.count } }
        #expect(abs(rows[0] - rows[1]) <= 12)
    }

    @Test func theSheetCommandIsToggleShortcuts() {
        #expect(Command.toggleShortcuts.json == #"{"type":"toggleShortcuts"}"#)
    }

    @Test func theWindowHasAMinimumThatFitsTheNav() {
        #expect(Chrome.minWindowWidth >= 640)
        #expect(Chrome.minWindowHeight >= 480)
    }
}
