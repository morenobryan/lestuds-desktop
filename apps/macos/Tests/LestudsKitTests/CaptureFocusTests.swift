import Testing

@testable import LestudsKit

@Suite struct CaptureFocusTests {
    @Test func clickingStraightIntoTheFieldBeginsAnEditOnTheFocusEdge() {
        var focus = CaptureFocus()
        let r1 = focus.focusChanged(to: true, rustEditing: false)
        #expect(r1)
        // Typing makes pushes with editing still false until Rust answers beginEdit; a
        // push must never move focus while the user holds it.
        let r2 = focus.pushed(editing: false)
        #expect(r2 == nil)
        let r3 = focus.pushed(editing: false)
        #expect(r3 == nil)
        #expect(focus.focused)
    }

    @Test func focusGainWhileRustIsAlreadyEditingSendsNothing() {
        var focus = CaptureFocus()
        let r4 = focus.pushed(editing: true)
        #expect(r4 == true)
        let r5 = focus.focusChanged(to: true, rustEditing: true)
        #expect(!r5)
    }

    @Test func rustDrivesFocusOnlyOnTheFalseToTrueEdge() {
        var focus = CaptureFocus()
        let r6 = focus.pushed(editing: false)
        #expect(r6 == nil)
        let r7 = focus.pushed(editing: true)
        #expect(r7 == true)
        _ = focus.focusChanged(to: true, rustEditing: true)
        let r8 = focus.pushed(editing: true)
        #expect(r8 == nil)
    }

    @Test func aLaterPushDoesNotPullFocusBackAfterTheUserBlurs() {
        var focus = CaptureFocus()
        _ = focus.pushed(editing: true)
        _ = focus.focusChanged(to: true, rustEditing: true)
        _ = focus.focusChanged(to: false, rustEditing: true)
        let r9 = focus.pushed(editing: true)
        #expect(r9 == nil)
        let r10 = focus.pushed(editing: true)
        #expect(r10 == nil)
        #expect(!focus.focused)
    }

    @Test func rustFinishingAnEditReleasesFocus() {
        var focus = CaptureFocus()
        _ = focus.pushed(editing: true)
        _ = focus.focusChanged(to: true, rustEditing: true)
        let r11 = focus.pushed(editing: false)
        #expect(r11 == false)
    }
}
