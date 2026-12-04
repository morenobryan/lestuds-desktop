import Testing

@testable import LestudsKit

@Suite struct ShellTests {
    @Test func appNameFollowsTheBundleChannel() {
        #expect(AppIdentity.name(info: ["CFBundleName": "Lestuds Dev"], processName: "Lestuds") == "Lestuds Dev")
        #expect(
            AppIdentity.name(
                info: ["CFBundleDisplayName": "Lestuds Dev", "CFBundleName": "x"], processName: "Lestuds")
                == "Lestuds Dev")
        #expect(AppIdentity.name(info: ["CFBundleName": "Lestuds"], processName: "p") == "Lestuds")
        #expect(AppIdentity.name(info: nil, processName: "Lestuds") == "Lestuds")
        #expect(AppIdentity.name(info: ["CFBundleName": ""], processName: "Lestuds") == "Lestuds")
    }

    @Test func normalQuitStopsTheCoreThenReplies() {
        var gate = TerminationGate()
        let first = gate.requested(hasCore: true)
        #expect(first.reply == .terminateLater && first.begin)
        let again = gate.requested(hasCore: true)
        #expect(again.reply == .terminateLater && !again.begin)
        #expect(gate.closed() == .stopCoreThenReply)
        #expect(gate.timedOut() == .nothing)
        #expect(gate.requested(hasCore: true).reply == .terminateNow)
    }

    /// Amended F5/R7: the 3 s fallback replies without `core.stop()` on the main thread.
    @Test func fallbackRepliesWithoutStoppingTheCore() {
        var gate = TerminationGate()
        _ = gate.requested(hasCore: true)
        #expect(gate.timedOut() == .replyOnly)
        #expect(gate.closed() == .nothing)
    }

    @Test func noCoreTerminatesAtOnce() {
        var gate = TerminationGate()
        let result = gate.requested(hasCore: false)
        #expect(result.reply == .terminateNow && !result.begin)
        #expect(gate.timedOut() == .nothing)
    }
}
