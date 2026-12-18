import AppKit
import Testing

@testable import LestudsKit

@Suite struct KeyMapTests {
    private func name(
        _ keyCode: UInt16, _ characters: String? = nil, _ ignoring: String? = nil,
        _ flags: NSEvent.ModifierFlags = []
    ) -> String? {
        KeyMap.name(
            keyCode: keyCode, characters: characters, ignoringModifiers: ignoring, flags: flags)
    }

    @Test func namedKeys() {
        #expect(name(53) == "escape")
        #expect(name(36, "\r") == "enter")
        #expect(name(76, "\u{3}") == "enter")
        #expect(name(51, "\u{7f}") == "backspace")
        #expect(name(117, "\u{F728}") == "delete")
        #expect(name(48, "\t") == "tab")
        #expect(name(126, "\u{F700}") == "up")
        #expect(name(125, "\u{F701}") == "down")
        #expect(name(123, "\u{F702}") == "left")
        #expect(name(124, "\u{F703}") == "right")
    }

    @Test func printableKeys() {
        #expect(name(38, "J", "j", [.shift]) == "J")
        #expect(name(24, "+", "=", [.shift]) == "+")
        #expect(name(49, " ", " ") == " ")
        #expect(name(40, "k", "k") == "k")
    }

    @Test func commandControlAndOptionUseTheUnmodifiedCharacter() {
        #expect(name(40, "k", "k", [.command]) == "k")
        #expect(name(40, "K", "K", [.command, .shift]) == "k")
        #expect(name(43, ",", ",", [.command]) == ",")
        #expect(name(8, "\u{3}", "c", [.control]) == "c")
        #expect(name(7, "≈", "x", [.option]) == "x")
    }

    @Test func unnamedKeysAreNil() {
        #expect(name(122, "\u{F704}") == nil)
        #expect(name(0, nil, nil) == nil)
        #expect(name(0, "", "") == nil)
    }

    private func key(_ name: String, command: Bool = false, shift: Bool = false) -> KeyEventInfo {
        KeyEventInfo(key: name, modifiers: Modifiers(command: command, shift: shift))
    }

    @Test func onlyTheFourthMouseButtonIsBack() {
        #expect(KeyMap.isBackButton(3))
        for other in [0, 1, 2, 4] { #expect(!KeyMap.isBackButton(other)) }
    }

    @Test func aRightwardSwipeIsBack() {
        #expect(KeyMap.isSwipeBack(deltaX: 1))
        #expect(!KeyMap.isSwipeBack(deltaX: -1))
        #expect(!KeyMap.isSwipeBack(deltaX: 0))
    }

    @Test func aScrollGestureDecidesItsDirectionOnItsFirstMovement() {
        typealias S = KeyMap.ScrollSwipe
        let began = S.idle.next(began: true, ended: false, deltaX: 0, deltaY: 0)
        #expect(began == .undecided)
        #expect(began.next(began: false, ended: false, deltaX: 6, deltaY: 1) == .horizontal)
        #expect(began.next(began: false, ended: false, deltaX: 1, deltaY: 6) == .vertical)
        // Horizontal fires once; later movement in the same gesture does not re-trigger.
        #expect(S.horizontal.next(began: false, ended: false, deltaX: 6, deltaY: 0) == .vertical)
        #expect(S.vertical.next(began: false, ended: false, deltaX: 9, deltaY: 0) == .vertical)
        #expect(S.vertical.next(began: false, ended: true, deltaX: 0, deltaY: 0) == .idle)
        // Momentum and plain wheel events never start one.
        #expect(S.idle.next(began: false, ended: false, deltaX: 9, deltaY: 0) == .idle)
    }

    @Test func commandBracketGoesBackOutsideFields() {
        #expect(KeyMap.alias(key("[", command: true), editing: nil) == KeyMap.back)
        #expect(KeyMap.forward(KeyMap.back, editing: nil))
        let inField = KeyMap.alias(key("[", command: true), editing: .search)
        #expect(inField == key("[", command: true))
        #expect(KeyMap.alias(key("["), editing: nil) == key("["))
        #expect(KeyMap.alias(key("[", command: true, shift: true), editing: nil).key == "[")
    }

    @Test func commandKAndCommaAlwaysForward() {
        for editing in [nil, FieldId.add(.title), .search, .port] {
            #expect(KeyMap.forward(key("k", command: true), editing: editing))
            #expect(KeyMap.forward(key(",", command: true), editing: editing))
        }
    }

    @Test func notEditingForwardsEverythingExceptSystemCommandKeys() {
        #expect(KeyMap.forward(key("j"), editing: nil))
        #expect(KeyMap.forward(key("escape"), editing: nil))
        #expect(KeyMap.forward(key("J", shift: true), editing: nil))
        #expect(!KeyMap.forward(key("q", command: true), editing: nil))
        #expect(!KeyMap.forward(key("w", command: true), editing: nil))
        #expect(!KeyMap.forward(key("m", command: true), editing: nil))
        #expect(!KeyMap.forward(key("h", command: true), editing: nil))
        #expect(KeyMap.forward(key("v", command: true), editing: nil))
    }

    @Test func commandVIsNativeInsideAField() {
        #expect(!KeyMap.forward(key("v", command: true), editing: .add(.title)))
        #expect(!KeyMap.forward(key("v", command: true), editing: .search))
    }

    @Test func editingForwardsOnlyEscapeAndFieldSpecificKeys() {
        #expect(KeyMap.forward(key("escape"), editing: .add(.title)))
        #expect(!KeyMap.forward(key("a"), editing: .add(.title)))
        #expect(!KeyMap.forward(key("enter"), editing: .add(.title)))
        #expect(!KeyMap.forward(key("up"), editing: .add(.title)))
        #expect(KeyMap.forward(key("up"), editing: .search))
        #expect(KeyMap.forward(key("down"), editing: .search))
        #expect(!KeyMap.forward(key("left"), editing: .search))
        #expect(KeyMap.forward(key("t", command: true), editing: .search))
        #expect(KeyMap.forward(key("x", command: true), editing: .search))
        #expect(KeyMap.forward(key("backspace", command: true), editing: .search))
        #expect(!KeyMap.forward(key("backspace"), editing: .search))
        #expect(!KeyMap.forward(key("x", command: true), editing: .add(.title)))
        #expect(!KeyMap.forward(key("x", command: true), editing: .port))
    }

    @Test func tabIsForwardedOnlyInPageFields() {
        for field in [DetailFieldId.page, .totalPages] {
            #expect(KeyMap.forward(key("tab"), editing: .detail(field)))
            #expect(KeyMap.forward(key("tab", shift: true), editing: .detail(field)))
        }
        #expect(!KeyMap.forward(key("tab"), editing: .detail(.notes)))
        #expect(!KeyMap.forward(key("tab"), editing: .detail(.positionHint)))
        #expect(!KeyMap.forward(key("tab"), editing: .add(.title)))
    }
}

@Suite struct AddSheetKeyTests {
    private func key(_ name: String, command: Bool = false) -> KeyEventInfo {
        KeyEventInfo(key: name, modifiers: Modifiers(command: command))
    }

    @Test func commandReturnSavesFromAnyAddField() {
        for field in AddFieldId.allCases {
            #expect(KeyMap.forward(key("enter", command: true), editing: .add(field)))
            // Plain Return is the field's own: a newline in the description, a save in the rest.
            #expect(!KeyMap.forward(key("enter"), editing: .add(field)))
            #expect(KeyMap.forward(key("escape"), editing: .add(field)))
        }
    }
}
