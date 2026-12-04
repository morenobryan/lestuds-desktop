// The quit handshake (R7, F5) as a value, so both exits are testable.
//
// Amended ruling F5/R7: the normal path is `closed` (the core has flushed), after which
// Swift stops the core (cheap, already finished) and replies. The 3 s fallback path replies
// to termination WITHOUT stopping the core: `stop()` blocks while the core thread is stuck,
// and calling it on the main thread there would hang the quit. The process exits anyway.
struct TerminationGate: Equatable {
    enum Reply: Equatable { case terminateNow, terminateLater }
    enum Finish: Equatable {
        /// The core flushed: stop it, then reply.
        case stopCoreThenReply
        /// The fallback fired: reply only, never stop the core on the main thread.
        case replyOnly
        case nothing
    }

    private var terminating = false
    private var replied = false

    /// `applicationShouldTerminate`. `begin` is true on the first request only.
    mutating func requested(hasCore: Bool) -> (reply: Reply, begin: Bool) {
        if replied || !hasCore { return (.terminateNow, false) }
        if terminating { return (.terminateLater, false) }
        terminating = true
        return (.terminateLater, true)
    }

    /// The core said `closed`.
    mutating func closed() -> Finish {
        guard terminating, !replied else { return .nothing }
        replied = true
        return .stopCoreThenReply
    }

    /// The 3 s fallback fired.
    mutating func timedOut() -> Finish {
        guard terminating, !replied else { return .nothing }
        replied = true
        return .replyOnly
    }
}
