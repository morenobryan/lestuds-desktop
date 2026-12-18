import CoreGraphics
import Foundation
import LestudsCommon
import SwiftUI
import Testing

@Suite struct CommonTests {
    private func home() -> URL {
        FileManager.default.temporaryDirectory.appending(path: "lestuds-common-\(UUID().uuidString)", directoryHint: .isDirectory)
    }

    // MARK: Capture files

    @Test func captureFileIsWrittenAtomicallyAsJSON() throws {
        let home = home()
        defer { try? FileManager.default.removeItem(at: home) }
        let when = Date(timeIntervalSince1970: 1_765_269_000)
        let url = try CaptureFile(url: "https://example.com/post", title: "A page", capturedAt: when).write(in: home)
        #expect(url.pathExtension == "json")
        #expect(url.deletingLastPathComponent().lastPathComponent == "captures")
        // Nothing but the finished file is left behind: the temporary name was renamed.
        let names = try FileManager.default.contentsOfDirectory(atPath: CaptureFile.directory(in: home).path)
        #expect(names == [url.lastPathComponent])

        let object = try #require(JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
        #expect(object["url"] as? String == "https://example.com/post")
        #expect(object["title"] as? String == "A page")
        #expect((object["capturedAt"] as? String)?.hasPrefix("2025-12-09T") == true)
    }

    @Test func eachCaptureGetsItsOwnFile() throws {
        let home = home()
        defer { try? FileManager.default.removeItem(at: home) }
        for index in 0..<3 { try CaptureFile(url: "https://example.com/\(index)").write(in: home) }
        #expect(try FileManager.default.contentsOfDirectory(atPath: CaptureFile.directory(in: home).path).count == 3)
    }

    @Test func aWebAddressIsFoundInSharedText() {
        #expect(CaptureFile.firstWebURL(in: "Look at https://example.com/a?b=1 now")?.absoluteString == "https://example.com/a?b=1")
        #expect(CaptureFile.firstWebURL(in: "mailto:me@example.com and ftp://example.com") == nil)
        #expect(CaptureFile.firstWebURL(in: "no links here") == nil)
        #expect(CaptureFile.firstWebURL(in: "a http://first.example then https://second.example")?.host() == "first.example")
    }

    // MARK: Widget file

    @Test func widgetFileDecodesTheContractAndIgnoresUnknownFields() throws {
        let json = """
        {"version":1,"updatedAt":"2026-12-09T08:31:00Z","place":"phone","minutes":15,
         "sentence":"15 minutes on the phone","future":true,
         "rows":[{"id":"abc","title":"T","kind":"Article","medium":"article","lane":"Rust","laneColour":2,
                  "length":"7 min","estMinutes":7,"progressLabel":null,"statusLabel":"Now",
                  "deepLink":"lestuds://item/abc"}],
         "inboxCount":3,"emptyMessage":"Nothing fits right now."}
        """
        let file = try WidgetFile.decode(Data(json.utf8))
        #expect(file.sentence == "15 minutes on the phone")
        #expect(file.rows.count == 1)
        #expect(file.rows[0].laneColour == 2)
        #expect(file.rows[0].progressLabel == nil)
        #expect(file.rows[0].url == URL(string: "lestuds://item/abc"))
        #expect(file.inboxCount == 3)
    }

    @Test func widgetFileLoadIsNilWithoutAFile() {
        #expect(WidgetFile.load(from: home()) == nil)
    }

    @Test func widgetFileLoadReadsWhatIsOnDisk() throws {
        let home = home()
        defer { try? FileManager.default.removeItem(at: home) }
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        try JSONEncoder().encode(WidgetFile.placeholder).write(to: WidgetFile.fileURL(in: home))
        #expect(WidgetFile.load(from: home) == .placeholder)
        try Data("garbage".utf8).write(to: WidgetFile.fileURL(in: home))
        #expect(WidgetFile.load(from: home) == nil)
    }

    // MARK: Icons, fonts, theme

    @Test func everyKindHasAnIconThatFitsItsBox() {
        for medium in Medium.allCases {
            let paths = KindIcons.paths(medium)
            #expect(!paths.isEmpty, "\(medium) has no icon")
            let bounds = paths.reduce(CGRect.null) { $0.union($1.boundingRect) }
            #expect(bounds.minX >= 0 && bounds.minY >= 0 && bounds.maxX <= 24 && bounds.maxY <= 24, "\(medium) \(bounds)")
            #expect(bounds.width > 8 && bounds.height > 8, "\(medium) is too small: \(bounds)")
        }
    }

    @Test func svgArcsAndRelativeCommandsParse() {
        let box = SVGPath.path("M3 6a2 2 0 0 1 2 -2h14a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-14a2 2 0 0 1 -2 -2l0 -12").boundingRect
        #expect(abs(box.minX - 3) < 0.01 && abs(box.maxX - 21) < 0.01)
        #expect(abs(box.minY - 4) < 0.01 && abs(box.maxY - 20) < 0.01)
        let circleish = SVGPath.path("M4 15v-3a8 8 0 0 1 16 0v3").boundingRect
        #expect(abs(circleish.minY - 4) < 0.05, "the arc must rise to y=4, got \(circleish)")
    }

    @Test func bundledFontsRegister() {
        #expect(Fonts.register() == 9)
        #expect(UIFont(name: "NewsreaderRoman-Regular", size: 17) != nil)
        #expect(UIFont(name: "NewsreaderRoman-SemiBold", size: 17) != nil)
        #expect(UIFont(name: "InstrumentSans-Bold", size: 17) != nil)
    }

    @Test func everyTypeStyleResolvesToARealFace() {
        Fonts.register()
        for style in [Ty.display, Ty.heading, Ty.section, Ty.title, Ty.body, Ty.label, Ty.meta, Ty.caps, Ty.key, Ty.board, Ty.column] {
            #expect(UIFont(name: style.postScriptName, size: style.size) != nil, "\(style.postScriptName)")
        }
        #expect(UIFont(name: Ty.title.with(italic: true).postScriptName, size: 17) != nil)
    }

    @Test func paletteFollowsTheColourScheme() {
        #expect(Palette.resolved(for: .light).isDark == false)
        #expect(Palette.resolved(for: .dark).isDark == true)
        #expect(Palette.light.ground == 0xF5F3EE)
        #expect(Palette.dark.ground == 0x111214)
        #expect(Palette.light.lanes.count == 8 && Palette.dark.lanes.count == 8)
        #expect(Palette.light.lane(9) == Palette.light.lanes[1])
        #expect(Palette.light.lane(-1) == Palette.light.lanes[7])
    }
}
