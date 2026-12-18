import LestudsCommon
import SwiftUI
import Testing
import WidgetKit

/// Renders the widget's drawing for every family and both colour schemes. Set
/// `TEST_RUNNER_LESTUDS_SHOT_DIR` to keep the PNGs (`scripts/ios-widget-shots.sh` does).
@MainActor @Suite struct WidgetRenderTests {
    private static let sizes: [(String, WidgetFamily, CGSize)] = [
        ("small", .systemSmall, CGSize(width: 158, height: 158)),
        ("medium", .systemMedium, CGSize(width: 338, height: 158)),
        ("large", .systemLarge, CGSize(width: 338, height: 354)),
        ("lock-rectangular", .accessoryRectangular, CGSize(width: 172, height: 76)),
        ("lock-inline", .accessoryInline, CGSize(width: 240, height: 24)),
    ]

    private static let busy = WidgetFile(
        place: "phone", minutes: 15, sentence: "15 minutes on the phone",
        rows: [
            row("1", "How to Do Great Work", .article, "Essays", 2, "52 min", "Now"),
            row("2", "Why Rust's borrow checker says no", .video, "Rust", 0, "22 min", "Fits"),
            row("3", "Summary of key rules, Butterick's Practical Typography", .article, "Design", 1, "13 min", "Fits"),
            row("4", "A conversation about reading slowly", .podcast, "Watch and listen", 5, "48 min", "Later"),
            row("5", "The Rust Programming Language", .book, "Rust", 0, "9 h", "Later"),
        ],
        inboxCount: 3, emptyMessage: "Nothing fits right now.")

    private static func row(_ id: String, _ title: String, _ medium: Medium, _ lane: String, _ colour: Int, _ length: String, _ status: String) -> WidgetFile.Row {
        WidgetFile.Row(
            id: id, title: title, kind: medium.title, medium: medium, lane: lane, laneColour: colour,
            length: length, statusLabel: status, deepLink: "lestuds://item/\(id)")
    }

    @Test func everyFamilyRendersInBothSchemes() throws {
        Fonts.register()
        let directory = ProcessInfo.processInfo.environment["LESTUDS_SHOT_DIR"].map(URL.init(fileURLWithPath:))
        for scheme in [ColorScheme.light, .dark] {
            let palette = Palette.resolved(for: scheme)
            for (name, family, size) in Self.sizes {
                for (variant, file) in [("busy", Self.busy), ("empty", WidgetFile(sentence: "", rows: [], emptyMessage: "Nothing fits right now."))] {
                    let view = UpNextContent(file: file, family: family)
                        .padding(family == .accessoryInline || family == .accessoryRectangular ? 0 : 16)
                        .frame(width: size.width, height: size.height, alignment: .topLeading)
                        .background(Color(hex: palette.ground))
                        .environment(\.colorScheme, scheme)
                    let renderer = ImageRenderer(content: view)
                    renderer.scale = 3
                    let image = try #require(renderer.uiImage, "\(name) \(variant) did not render")
                    #expect(image.size.width > 0)
                    if let directory, let data = image.pngData() {
                        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
                        try data.write(to: directory.appending(path: "widget-\(name)-\(variant)-\(scheme == .dark ? "dark" : "light").png"))
                    }
                }
            }
        }
    }
}
