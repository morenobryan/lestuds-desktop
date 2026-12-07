// Banners (dismiss, undo), inbox row recovery and the Reader's scroll keys.
import AppKit
import Foundation
import Testing

@testable import LestudsKit

@MainActor @Suite struct BannerButtonsTests {
    @Test func theChromeBannersCarryTheirButtonsFromRust() throws {
        let (state, _) = try Fixture.state("banners")
        // API status cannot be dismissed; the error and the notice can.
        #expect(state.banners.map(\.kind) == [.api, .error, .notice])
        #expect(state.banners.map { $0.dismissLabel != nil } == [false, true, true])
        #expect(state.banners.allSatisfy { $0.actionLabel == nil })
        #expect(BannerStyle.dismissCommand(state.banners[0]) == nil)
        #expect(BannerStyle.dismissCommand(state.banners[1]) == .dismissBanner(.error))
        #expect(BannerStyle.dismissCommand(state.banners[2]) == .dismissBanner(.notice))
    }

    @Test func anOfferedUndoSendsUndo() throws {
        let (state, _) = try Fixture.state("banners-undo")
        let notice = try #require(state.banners.last)
        #expect(notice.text == "Snoozed for a day")
        #expect(notice.actionLabel == "Undo \u{2318}Z")
        #expect(BannerStyle.actionCommand(notice) == .undo)
    }

    @Test func theBannerButtonsSendTheirCommands() throws {
        let bridge = FakeBridge()
        let store = AppStore(bridge: bridge)
        let banner = BannerState(
            tone: .info, text: "Marked done", kind: .notice, dismissLabel: "Dismiss",
            actionLabel: "Undo")
        BannerStyle.action(banner, store: store)?.perform()
        BannerStyle.dismiss(banner, store: store)?.perform()
        #expect(bridge.sent == [#"{"type":"undo"}"#, #"{"kind":"notice","type":"dismissBanner"}"#])
    }
}

@Suite struct InboxRecoveryTests {
    @Test func aRowWithoutActionsDecodesWithoutThem() throws {
        let (state, _) = try Fixture.state("inbox")
        let inbox = try #require(state.inbox)
        #expect(inbox.rows.allSatisfy { $0.actions == nil })
    }

    @Test func rowActionsDecode() throws {
        let json = """
            {"id":"11111111-1111-4111-8111-111111111111","title":"t","medium":"article",
             "kind":"Article","length":"\u{2014}","urlLine":"u","statusLine":"Couldn't fetch the page",
             "failed":true,"selected":false,"inBatch":false,
             "actions":{"retryLabel":"Retry","openLinkLabel":"Open link"}}
            """
        let row = try JSONDecoder().decode(InboxRowState.self, from: Data(json.utf8))
        #expect(row.actions == InboxRowActionsState(retryLabel: "Retry", openLinkLabel: "Open link"))
        #expect(row.failed)
    }
}

@MainActor @Suite struct ReaderKeyboardTests {
    private func key(_ name: String, shift: Bool = false, command: Bool = false) -> KeyEventInfo {
        KeyEventInfo(key: name, modifiers: Modifiers(command: command, shift: shift))
    }

    private let metrics = ScrollMetrics(offset: 500, content: 3000, container: 800)

    @Test func scrollKeysMapToSteps() {
        #expect(ReaderScrollStep(key("down")) == .line(down: true))
        #expect(ReaderScrollStep(key("up")) == .line(down: false))
        #expect(ReaderScrollStep(key("pagedown")) == .page(down: true))
        #expect(ReaderScrollStep(key("pageup")) == .page(down: false))
        #expect(ReaderScrollStep(key(" ")) == .page(down: true))
        #expect(ReaderScrollStep(key(" ", shift: true)) == .page(down: false))
        #expect(ReaderScrollStep(key("home")) == .edge(top: true))
        #expect(ReaderScrollStep(key("end")) == .edge(top: false))
        #expect(ReaderScrollStep(key("j")) == nil)
        #expect(ReaderScrollStep(key("down", command: true)) == nil)
    }

    @Test func stepsLandWithinTheContent() {
        #expect(ReaderScrollStep.line(down: true).target(from: metrics) == 556)
        #expect(ReaderScrollStep.line(down: false).target(from: metrics) == 444)
        #expect(ReaderScrollStep.page(down: true).target(from: metrics) == 1220)
        #expect(ReaderScrollStep.page(down: false).target(from: metrics) == 0)
        #expect(ReaderScrollStep.edge(top: false).target(from: metrics) == 2200)
        let top = ScrollMetrics(offset: 10, content: 3000, container: 800)
        #expect(ReaderScrollStep.page(down: false).target(from: top) == 0)
        let bottom = ScrollMetrics(offset: 2190, content: 3000, container: 800)
        #expect(ReaderScrollStep.page(down: true).target(from: bottom) == 2200)
    }

    @Test func pageAndEdgeKeysHaveNames() {
        #expect(KeyMap.name(keyCode: 116, characters: "\u{F72C}", ignoringModifiers: nil, flags: []) == "pageup")
        #expect(KeyMap.name(keyCode: 121, characters: "\u{F72D}", ignoringModifiers: nil, flags: []) == "pagedown")
        #expect(KeyMap.name(keyCode: 115, characters: "\u{F729}", ignoringModifiers: nil, flags: []) == "home")
        #expect(KeyMap.name(keyCode: 119, characters: "\u{F72B}", ignoringModifiers: nil, flags: []) == "end")
    }

    @Test func inTheReaderTheArrowsScrollInsteadOfReachingRust() throws {
        let bridge = FakeBridge()
        let store = AppStore(bridge: bridge)
        let (state, _) = try Fixture.state("reader")
        store.apply(.state(state, effects: []))
        #expect(store.handle(key: key("down"), editing: nil))
        #expect(store.readerScroll?.step == .line(down: true))
        #expect(store.handle(key: key(" "), editing: nil))
        #expect(store.readerScroll?.step == .page(down: true))
        #expect(store.readerScroll?.token == 2)
        #expect(bridge.sent.isEmpty, "scroll keys must not be swallowed into Rust's controller")
    }

    /// The Reader fixture with one overlay's state copied in from its own fixture.
    private func readerState(withOverlay name: String, from fixture: String) throws -> ViewState {
        func object(_ fixture: String) throws -> [String: Any] {
            let url = try #require(
                Bundle.module.url(forResource: fixture, withExtension: "json", subdirectory: "Fixtures"))
            let json = try JSONSerialization.jsonObject(with: Data(contentsOf: url))
            return try #require((json as? [String: Any])?["state"] as? [String: Any])
        }
        var reader = try object("reader")
        let overlay = try object(fixture)[name]
        #expect(overlay != nil && !(overlay is NSNull), "the \(fixture) fixture carries \(name)")
        reader[name] = overlay
        let data = try JSONSerialization.data(withJSONObject: reader)
        return try JSONDecoder().decode(ViewState.self, from: data)
    }

    @Test func anOverlayKeepsTheReaderFromClaimingScrollKeys() throws {
        for (name, fixture) in [("pairing", "pairing"), ("palette", "palette"), ("shortcuts", "shortcuts")] {
            let bridge = FakeBridge()
            let store = AppStore(bridge: bridge)
            store.apply(.state(try readerState(withOverlay: name, from: fixture), effects: []))
            #expect(store.handle(key: key("down"), editing: nil), "\(name)")
            #expect(store.readerScroll == nil, "\(name) overlay must keep scroll keys for Rust")
            #expect(bridge.sent.count == 1, "\(name)")
        }
    }

    @Test func outsideTheReaderTheSameKeysStillGoToRust() throws {
        let bridge = FakeBridge()
        let store = AppStore(bridge: bridge)
        let (state, _) = try Fixture.state("bench")
        store.apply(.state(state, effects: []))
        #expect(store.handle(key: key("down"), editing: nil))
        #expect(store.readerScroll == nil)
        #expect(bridge.sent.count == 1)
        // Page keys are not Rust's: they stay native outside the Reader.
        #expect(!store.handle(key: key("pagedown"), editing: nil))
    }

    @Test func commandZIsForwardedAsUndoOnlyOutsideAField() {
        let undo = KeyEventInfo(key: "z", modifiers: Modifiers(command: true))
        #expect(KeyMap.forward(undo, editing: nil))
        #expect(!KeyMap.forward(undo, editing: .newLane))
        let redo = KeyEventInfo(key: "z", modifiers: Modifiers(command: true, shift: true))
        #expect(!KeyMap.forward(redo, editing: nil))
    }
}
