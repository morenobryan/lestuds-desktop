import Foundation
import Testing

@testable import LestudsKit

@Suite struct CommandEncodingTests {
    private let id = Uid(raw: "22222222-2222-2222-2222-222222222222")

    @Test func keyCarriesModifiersAndRepeat() {
        let command = Command.key(
            KeyInput(key: "k", modifiers: Modifiers(command: true), isRepeat: false))
        #expect(
            command.json
                == #"{"key":"k","modifiers":{"alt":false,"command":true,"control":false,"shift":false},"repeat":false,"type":"key"}"#
        )
    }

    @Test func setTextOnACommandField() {
        let command = Command.setText(field: .command(section: id, kind: .refresh), text: "git pull")
        #expect(
            command.json
                == #"{"field":{"kind":"refresh","section":"22222222-2222-2222-2222-222222222222","type":"command"},"text":"git pull","type":"setText"}"#
        )
    }

    @Test func reviewAcceptTargetsAVerdict() {
        #expect(
            Command.reviewAccept(target: .verdict(id)).json
                == #"{"target":{"verdict":"22222222-2222-2222-2222-222222222222"},"type":"reviewAccept"}"#
        )
    }

    @Test func unitAndSimpleCommands() {
        #expect(Command.toggleSearch.json == #"{"type":"toggleSearch"}"#)
        #expect(Command.windowClosing.json == #"{"type":"windowClosing"}"#)
        #expect(Command.navigate(.settings).json == #"{"type":"navigate","view":"settings"}"#)
        #expect(Command.navigate(.library).json == #"{"type":"navigate","view":"library"}"#)
        #expect(
            Command.setLibraryStatus(.done).json == #"{"status":"done","type":"setLibraryStatus"}"#)
        #expect(Command.setLibraryLane(nil).json == #"{"section":null,"type":"setLibraryLane"}"#)
        #expect(Command.paste("a b").json == #"{"text":"a b","type":"paste"}"#)
        #expect(
            Command.beginEdit(.add(.link)).json
                == #"{"field":{"field":"link","type":"add"},"type":"beginEdit"}"#)
        #expect(
            Command.beginEdit(.detail(.positionHint)).json
                == #"{"field":{"field":"positionHint","type":"detail"},"type":"beginEdit"}"#)
    }

    @Test func optionalsEncodeAsNull() {
        #expect(Command.setMinutes(nil).json == #"{"minutes":null,"type":"setMinutes"}"#)
        #expect(Command.setMinutes(15).json == #"{"minutes":15,"type":"setMinutes"}"#)
        #expect(Command.setLane(nil).json == #"{"section":null,"type":"setLane"}"#)
    }

    @Test func enumsUseTheirWireSpelling() {
        #expect(
            Command.setReaderFont(.large).json == #"{"size":"l","type":"setReaderFont"}"#)
        #expect(
            Command.setReaderWidth(.narrow).json == #"{"type":"setReaderWidth","width":"narrow"}"#)
        #expect(Command.reviewTab(.verdicts).json == #"{"tab":"verdicts","type":"reviewTab"}"#)
        #expect(
            Command.moveItem(id: id, direction: .down).json
                == #"{"direction":"down","id":"22222222-2222-2222-2222-222222222222","type":"moveItem"}"#
        )
        #expect(Command.setPlace(.bed).json == #"{"place":"bed","type":"setPlace"}"#)
        #expect(
            Command.readerScrolled(0.5).json == #"{"fraction":0.5,"type":"readerScrolled"}"#)
    }
}

@Suite struct SharedEncoderTests {
    @Test func repeatedEncodingIsStable() {
        let command = Command.key(KeyInput(key: "a/b", modifiers: Modifiers(), isRepeat: false))
        #expect(command.json == command.json)
        #expect(command.json.contains("\"a/b\""))
    }
}
