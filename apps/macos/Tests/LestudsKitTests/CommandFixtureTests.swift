import Foundation
import Testing

@testable import LestudsKit

/// Rust ignores unknown or misspelt tags silently, so every Swift `Command` is
/// encoded and compared with what Rust itself serialises for the same value
/// (`commands::command_fixture_is_current` writes Fixtures/commands.json).
@Suite struct CommandFixtureTests {
    static let a = Uid(raw: "11111111-1111-4111-8111-111111111111")
    static let b = Uid(raw: "22222222-2222-4222-8222-222222222222")

    /// The same list, in the same order, as `all()` in tests/swift_generated.rs.
    static let all: [Command] = [
        .key(KeyInput(key: "j", modifiers: Modifiers(command: true, alt: true), isRepeat: true)),
        .key(KeyInput(key: "escape")),
        .paste("pasted"),
        .navigate(.settings),
        .toggleSearch,
        .toggleShortcuts,
        .dismissBenchGuide,
        .showBenchGuide,
        .beginEdit(.add(.link)),
        .endEdit(.add(.link)),
        .setText(field: .add(.title), text: "A title"),
        .setText(field: .search, text: "query"),
        .submit(.port),
        .submit(.newLane),
        .beginEdit(.newLaneSetting),
        .setText(field: .laneName(section: a), text: "Go"),
        .cancelEdit(.command(section: a, kind: .audit)),
        .selectBench(a),
        .openItem(a),
        .completeItem(a),
        .snoozeItem(a),
        .moveItem(id: a, direction: .down),
        .setItemLane(id: a, section: b),
        .setItemMedium(id: b, medium: .video),
        .setItemEstimate(id: a, minutes: 45),
        .setItemEstimate(id: b, minutes: nil),
        .openEstimate(a),
        .closeEstimate,
        .submitEstimate,
        .beginEdit(.estimate),
        .setText(field: .estimate, text: "1h30"),
        .submit(.estimate),
        .cancelEdit(.estimate),
        .setMinutes(15),
        .setMinutes(nil),
        .setPlace(.bed),
        .setLane(b),
        .setLane(nil),
        .cycleLane,
        .toggleFocus,
        .openAdd,
        .closeAdd,
        .setAddKind(.book),
        .setAddLane(nil),
        .setAddLane(b),
        .submitAdd,
        .extract,
        .refresh,
        .selectInbox(a),
        .selectLibrary(b),
        .openLibraryItem(a),
        .setLibraryStatus(.done),
        .setLibraryLane(b),
        .setLibraryLane(nil),
        .toggleBatch(a),
        .triageItem(id: a, section: "AI"),
        .triageBatch(section: "AI"),
        .openLanePicker,
        .clearBatch,
        .closeLanePicker,
        .closeReader,
        .completeOpen,
        .deleteItem(b),
        .dismissBanner(.notice),
        .undo,
        .retryExtraction(a),
        .openInboxLink(b),
        .setReaderFont(.large),
        .setReaderWidth(.narrow),
        .readerScrolled(0.5),
        .openLink("https://example.test/a"),
        .detailBack,
        .detailOpenExternal,
        .detailMarkConsumed,
        .detailSave,
        .reviewTab(.verdicts),
        .reviewSection(b),
        .reviewSection(nil),
        .reviewTrigger(.refresh),
        .reviewAccept(target: .suggestion(a)),
        .reviewReject(target: .verdict(b)),
        .selectReview(target: .suggestion(b)),
        .searchSelect(a),
        .searchOpen,
        .searchDone,
        .searchClose,
        .requestRotate,
        .cancelRotate,
        .confirmRotate,
        .copyToken,
        .removeOrigin("chrome-extension://abc"),
        .toggleAutoFile,
        .toggleCalendar,
        .toggleSectionFocus(b),
        .createLane("Go"),
        .renameLane(section: a, name: "Systems"),
        .setLaneColour(section: a, colour: 6),
        .setLaneColour(section: b, colour: nil),
        .moveLane(section: a, direction: .up),
        .removeLane(b),
        .saveCommand(.detail(.totalPages)),
        .clearCommand(.command(section: a, kind: .refresh)),
        .backupNow,
        .pairingAllow,
        .pairingDeny,
        .windowActivated,
        .windowClosing,
    ]

    static func rustCommands() throws -> [[String: Any]] {
        let url = try #require(
            Bundle.module.url(
                forResource: "commands", withExtension: "json", subdirectory: "Fixtures"))
        let object = try JSONSerialization.jsonObject(with: Data(contentsOf: url))
        return try #require(object as? [[String: Any]])
    }

    @Test func everySwiftCommandEncodesExactlyAsRustSerialisesIt() throws {
        let rust = try Self.rustCommands()
        #expect(rust.count == Self.all.count, "the Swift and Rust lists differ in length")
        for (index, command) in Self.all.enumerated() where index < rust.count {
            let data = try Data(command.encoded().utf8)
            let swift = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
            let expected = rust[index]
            #expect(
                swift["type"] as? String == expected["type"] as? String,
                "tag drift at \(index): \(String(describing: swift["type"])) vs \(String(describing: expected["type"]))"
            )
            #expect(
                NSDictionary(dictionary: swift).isEqual(to: expected),
                "shape drift at \(index) (\(String(describing: expected["type"]))): \(swift) vs \(expected)"
            )
        }
    }

    @Test func swiftCoversEveryRustTag() throws {
        let rust = Set(try Self.rustCommands().compactMap { $0["type"] as? String })
        let swift = Set(
            try Self.all.map { command in
                let data = try Data(command.encoded().utf8)
                let object = try #require(
                    try JSONSerialization.jsonObject(with: data) as? [String: Any])
                return try #require(object["type"] as? String)
            })
        #expect(swift == rust)
    }
}
