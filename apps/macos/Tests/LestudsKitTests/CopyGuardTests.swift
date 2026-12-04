// Fails when a user-visible string literal appears in the SwiftUI screens.
//
// Binding ruling: every word the user reads comes from the Rust ViewState. The only
// literals allowed in Swift are key-legend chips and icon glyphs, listed below.
// Accessibility identifiers (`id:`) and SF Symbol names are not copy and are not scanned.
//
// The scan is a regex over the sources, so it catches the usual shapes (Text, Button,
// Label, label:, title:, prompt:, placeholder:, accessibilityLabel, help) but not a
// literal first assigned to a variable. That is the accepted limit; review covers the rest.
//
// Menu.swift and AppDelegate.swift are native macOS chrome (the menu bar, the window
// name, the startup alert). They have no GPUI counterpart in ViewState and are not scanned.
import Foundation
import Testing

@Suite struct CopyGuardTests {
    /// Key-legend chips and icon glyphs: the only literals Swift may keep.
    static let allowed: Set<String> = [
        "↵", "x", "s", "f", "u", "esc", "1", "2", "3", "4", "−", "+", "[", "]",
        "×", "★", "←", "↑", "↓", "⌘K", "⚙",
    ]

    static let exemptFiles: Set<String> = ["Menu.swift", "AppDelegate.swift"]

    static let pattern = try! NSRegularExpression(
        pattern: #"(?:\bText|\bButton|\bLabel|\.help|\.accessibilityLabel|\blabel:|\btitle:|\bprompt:|\bplaceholder:)\(?\s*"((?:[^"\\]|\\.)*)""#)

    /// A literal is copy when, once interpolations are removed, it holds anything but
    /// an allowed chip or glyph, or whitespace and punctuation-free emptiness.
    static func isCopy(_ literal: String) -> Bool {
        let bare = literal.replacingOccurrences(
            of: #"\\\([^)]*\)"#, with: "", options: .regularExpression)
        if bare.isEmpty || allowed.contains(bare) { return false }
        return bare.unicodeScalars.contains { $0.properties.isAlphabetic }
            || !bare.trimmingCharacters(in: .whitespaces).isEmpty
    }

    static func violations(in text: String) -> [String] {
        let range = NSRange(text.startIndex..., in: text)
        return pattern.matches(in: text, range: range).compactMap { match in
            guard let literal = Range(match.range(at: 1), in: text).map({ String(text[$0]) }),
                isCopy(literal)
            else { return nil }
            return literal
        }
    }

    @Test func screensAndShellHoldNoCopy() throws {
        let sources = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Sources/LestudsKit")
        var found: [String] = []
        var scanned = 0
        for folder in ["Screens", "Shell"] {
            let dir = sources.appendingPathComponent(folder)
            for file in try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted()
            where file.hasSuffix(".swift") && !Self.exemptFiles.contains(file) {
                let text = try String(contentsOf: dir.appendingPathComponent(file), encoding: .utf8)
                scanned += 1
                found += Self.violations(in: text).map { "\(folder)/\(file): \"\($0)\"" }
            }
        }
        #expect(scanned > 10, "the scan found too few files; is the path right?")
        #expect(found.isEmpty, "user-visible literals must come from ViewState: \(found)")
    }

    @Test func theScanCatchesCopyAndAllowsChips() {
        #expect(Self.violations(in: #"Text("Hello")"#) == ["Hello"])
        #expect(Self.violations(in: #"PillButton(label: "Done", id: "x")"#) == ["Done"])
        #expect(Self.violations(in: #".accessibilityLabel("Settings")"#) == ["Settings"])
        #expect(Self.violations(in: #"Text("\(count) left")"#) == [#"\(count) left"#])
        #expect(Self.violations(in: #"KeyChip(label: "esc", kind: .card)"#).isEmpty)
        #expect(Self.violations(in: #"PillButton(label: "×", id: "pair-close")"#).isEmpty)
        #expect(Self.violations(in: #"Text("\(lane.count)")"#).isEmpty)
        #expect(Self.violations(in: #"Text("★")"#).isEmpty)
    }
}
