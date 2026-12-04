import Foundation
import Testing

@testable import LestudsKit

enum Fixture {
    static let names = [
        "bench", "inbox", "reader", "detail", "review", "settings", "palette", "pairing",
        "closed", "fatal",
    ]

    static func load(_ name: String) throws -> Push {
        let url = try #require(
            Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try JSONDecoder().decode(Push.self, from: Data(contentsOf: url))
    }

    static func state(_ name: String) throws -> (ViewState, [Effect]) {
        guard case .state(let state, let effects) = try load(name) else {
            throw FixtureError.notState(name)
        }
        return (state, effects)
    }
}

enum FixtureError: Error { case notState(String) }

@Suite struct DecodingTests {
    @Test(arguments: Fixture.names) func everyFixtureDecodes(name: String) throws {
        _ = try Fixture.load(name)
    }

    @Test func benchCarriesChromeAndCapture() throws {
        let (state, effects) = try Fixture.state("bench")
        #expect(state.view == .bench)
        #expect(state.windowTitle == "Lestuds")
        #expect(state.nav.inboxCount == 3)
        #expect(state.nav.reviewCount == 1)
        #expect(state.banners.map(\.tone) == [.info, .error])
        #expect(state.capture?.url.text == "https://example.com/a")
        #expect(state.capture?.url.revision == 2)
        #expect(state.capture?.editing == true)
        #expect(state.bench != nil)
        #expect(state.settings == nil)
        #expect(effects.isEmpty)
    }

    @Test func eachScreenFixtureSelectsItsView() throws {
        let expected: [(String, Screen)] = [
            ("inbox", .inbox), ("reader", .reader), ("detail", .detail),
            ("review", .review), ("settings", .settings),
        ]
        for (name, screen) in expected {
            let (state, _) = try Fixture.state(name)
            #expect(state.view == screen)
        }
    }

    @Test func effectsDecode() throws {
        #expect(try Fixture.state("settings").1 == [.copyText("token-123")])
        #expect(try Fixture.state("inbox").1 == [.openUrl("https://example.com/a")])
        #expect(try Fixture.state("closed").1 == [.closed])
    }

    @Test func overlaysAndFocusDecode() throws {
        let (palette, _) = try Fixture.state("palette")
        #expect(palette.palette != nil)
        #expect(palette.focus == .search)
        let (pairing, _) = try Fixture.state("pairing")
        #expect(pairing.pairing != nil)
    }

    @Test func fatalDecodes() throws {
        #expect(try Fixture.load("fatal") == .fatal("Could not open the library"))
    }

    @Test func fieldIdsRoundTripTheirWireShape() throws {
        let id = Uid(raw: "11111111-1111-1111-1111-111111111111")
        let fields: [FieldId] = [
            .url, .search, .port, .command(section: id, kind: .audit), .detail(.totalPages),
        ]
        for field in fields {
            let data = try JSONEncoder().encode(field)
            #expect(try JSONDecoder().decode(FieldId.self, from: data) == field)
        }
    }
}
