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
        #expect(SettingsContent.tokenText(s) == "•••• abcd")
        #expect(SettingsContent.tokenText(s).count == 9)
        #expect(Command.copyToken.json == #"{"type":"copyToken"}"#)
    }

    @Test func fixedCopyComesFromTheState() throws {
        let l = try body().labels
        #expect(l.title == "Settings")
        #expect(l.rotate == "Rotate token…")
        #expect(l.confirmRotate == "Rotate token")
        #expect(l.focusTag == "★ focus")
        #expect(l.noSections == "No lanes yet.")
        #expect(l.lossyWarning.hasPrefix("This command has spaces"))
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

    @Test func everydayPanelsComeBeforeTheAdvancedOnes() {
        #expect(SettingsContent.everydayPanels == [.reader, .capture, .calendar, .lanes, .backup, .icloud])
        #expect(SettingsContent.advancedPanels == [.connection, .token, .origins, .commands])
        let all = SettingsContent.everydayPanels + SettingsContent.advancedPanels
        #expect(Set(all).count == 10)
    }

    @Test func laneCommandsReadPlainlyAndKeepTheDetailBehindADisclosure() throws {
        let s = try body()
        #expect(s.labels.sectionCommands == "Lane commands")
        #expect(s.labels.defaultSection == "Last used lane")
        #expect(s.labels.advanced == "Advanced")
        #expect(s.labels.commandsHow == "How commands run")
        #expect(s.labels.commandsSummary.hasSuffix("in each lane."))
        #expect(!s.commandsHelp.isEmpty)
        #expect(s.labels.retention == "Keeps")
    }

    @Test func compactSegmentsCarryTheirFullNames() throws {
        let s = try body()
        // Settings spells the names out, so no tooltip repeats them.
        #expect(s.reader.fontOptions.map(\.label) == ["Small", "Medium", "Large"])
        #expect(s.reader.fontOptions.allSatisfy { $0.help == nil })
        #expect(s.reader.widthOptions.allSatisfy { $0.help == nil })
        let (state, _) = try Fixture.state("reader")
        let reader = try #require(state.reader)
        #expect(reader.doneLabel == "Mark done")
        #expect(reader.fontOptions.map(\.help) == ["Small text", "Medium text", "Large text"])
        #expect(reader.widthOptions.map(\.help) == ["Narrow column", "Medium column", "Wide column"])
    }
}
