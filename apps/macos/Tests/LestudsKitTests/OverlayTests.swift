import AppKit
import SwiftUI
import Testing

@testable import LestudsKit

@MainActor @Suite struct OverlayTests {
    @Test func bannersFixtureKeepsHeaderOrderAndTones() throws {
        let (state, _) = try Fixture.state("banners")
        #expect(state.banners.map(\.tone) == [.info, .error, .info])
        #expect(state.banners[0].text.hasPrefix("API unavailable"))
        #expect(state.banners[1].text == "Could not open the link")
        #expect(state.palette == nil && state.pairing == nil)
    }

    @Test func bannerTonesEachTakeTheirOwnFillAndBorder() {
        for p in [Palette.light, Palette.dark] {
            let info = BannerColours(tone: .info, palette: p)
            let notice = BannerColours(tone: .notice, palette: p)
            let error = BannerColours(tone: .error, palette: p)
            #expect(info.fill == p.focusTint && info.border == p.lamp && info.ink == p.text)
            #expect(notice.fill == p.successTint && notice.border == p.success && notice.ink == p.text)
            #expect(error.border == p.danger && error.ink == p.danger)
            // Every tone is filled: none of them sits on the bare ground.
            #expect(Set([info.fill, notice.fill, error.fill]).count == 3)
            #expect(![info.fill, notice.fill, error.fill].contains(p.ground))
        }
    }

    @Test func paletteFixtureCarriesResultsAndHints() throws {
        let palette = try #require(try Fixture.state("palette").0.palette)
        #expect(palette.phase == .results)
        #expect(palette.rows.count == 1 && palette.rows[0].selected)
        #expect(palette.hints.contains(HintState(key: "⌘X", action: "mark done")))
        #expect(try Fixture.state("palette").0.focus == .search)
        #expect(palette.resultsCaps == "RESULTS")
        #expect([palette.openLabel, palette.doneLabel, palette.closeLabel] == ["Open", "Mark done", "Close"])
    }

    @Test func pairingFixturesShowNoticeOnlyOnFailure() throws {
        let plain = try #require(try Fixture.state("pairing").0.pairing)
        #expect(plain.notice == nil && !plain.busy)
        #expect(plain.title == "Connect browser extension")
        #expect(plain.caution.hasPrefix("Only allow this"))
        #expect(plain.waitingLabel == "Waiting for Lestuds…")
        #expect([plain.denyLabel, plain.allowLabel] == ["Deny", "Allow"])
        let failed = try #require(try Fixture.state("pairing-error").0.pairing)
        #expect(failed.notice == "The extension did not respond")
    }

    @Test func overlaysLayOutFromFixtures() throws {
        _ = Fonts.register()
        let store = AppStore(bridge: NullBridge())
        let palette = try #require(try Fixture.state("palette").0.palette)
        let pairing = try #require(try Fixture.state("pairing-error").0.pairing)
        for view in [
            AnyView(PaletteView(store: store, palette: palette)),
            AnyView(PairingView(store: store, pairing: pairing)),
        ] {
            let host = NSHostingView(rootView: view.environment(\.palette, .light))
            host.frame = NSRect(x: 0, y: 0, width: 980, height: 720)
            host.layoutSubtreeIfNeeded()
            #expect(host.fittingSize.width > 0)
        }
    }
}

private final class NullBridge: CoreBridge {
    func send(_ json: String) {}
}
