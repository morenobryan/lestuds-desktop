import AppKit
import Testing

@testable import LestudsKit

@Suite struct FontsTests {
    static let postScriptNames = [
        "NewsreaderRoman-Regular", "NewsreaderRoman-Medium", "NewsreaderRoman-SemiBold",
        "NewsreaderItalic-Italic", "NewsreaderItalic-MediumItalic",
        "InstrumentSans-Regular", "InstrumentSans-Medium", "InstrumentSans-SemiBold",
        "InstrumentSans-Bold",
    ]

    @Test func registersTheNineFaces() {
        #expect(Fonts.register() == 9)
    }

    @Test func everyPostScriptNameResolves() {
        _ = Fonts.register()
        for name in Self.postScriptNames {
            #expect(NSFont(name: name, size: 14) != nil, "\(name) did not resolve")
        }
    }

    @Test func typeStylesPickAnExistingFace() {
        _ = Fonts.register()
        for style in [Ty.display, Ty.heading, Ty.section, Ty.title, Ty.body, Ty.label, Ty.meta, Ty.caps, Ty.key] {
            #expect(Self.postScriptNames.contains(style.postScriptName))
        }
    }
}
