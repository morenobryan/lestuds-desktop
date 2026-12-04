import Foundation
import Testing

@testable import LestudsKit

@Suite struct SettingsViewTests {
    private func body(_ name: String = "settings") throws -> SettingsBodyState {
        let (state, _) = try Fixture.state(name)
        return try #require(state.settings?.body)
    }

    @Test func segmentsMapToTheWireCommands() throws {
        let s = try body()
        #expect(s.reader.fontOptions.compactMap(SettingsCommands.readerFont).map(\.json) == [
            #"{"size":"s","type":"setReaderFont"}"#, #"{"size":"m","type":"setReaderFont"}"#,
            #"{"size":"l","type":"setReaderFont"}"#,
        ])
        #expect(s.reader.widthOptions.compactMap(SettingsCommands.readerWidth).count == 3)
        #expect(SettingsCommands.readerFont(SegmentState(label: "?", active: false, value: "x")) == nil)
    }

    @Test func tokenCarriesOnlyTheMaskedDisplay() throws {
        let s = try body()
        #expect(s.tokenDisplay == "•••• abcd")
        #expect(s.tokenTail == "abcd")
    }

    @Test func loadingHasNoBody() throws {
        let (state, _) = try Fixture.state("settings-loading")
        #expect(state.settings?.body == nil)
        #expect(state.settings?.loading != nil)
    }

    @Test func fieldCommandsEncodeTheFieldIdentity() throws {
        let s = try body()
        let row = try #require(s.commandRows.first)
        #expect(Command.saveCommand(row.refresh.field).json.contains(#""kind":"refresh""#))
        #expect(Command.beginEdit(.port).json == #"{"field":{"type":"port"},"type":"beginEdit"}"#)
    }
}
