// R9: Swift owns a native field's text while it is focused and adopts Rust's text only
// when `revision` increases.
struct TextFieldModel: Equatable, Sendable {
    var text: String
    private(set) var revision: UInt64
    /// The last text Rust is known to hold: what this field sent, or what it adopted.
    /// Edits are compared against this, never against the latest pushed echo, which lags
    /// a round trip behind (typing then deleting within one round trip must still send).
    private(set) var lastSent: String

    init(text: String = "", revision: UInt64 = 0) {
        self.text = text
        self.revision = revision
        lastSent = text
    }

    /// The text to send after a local change, or nil when Rust already holds it.
    mutating func edited() -> String? {
        guard text != lastSent else { return nil }
        lastSent = text
        return text
    }

    /// True when Rust's text replaced the local text (so a caret needs placing).
    @discardableResult
    mutating func adopt(_ value: TextValue, focused: Bool) -> Bool {
        guard !focused || value.revision > revision else { return false }
        let changed = text != value.text
        text = value.text
        lastSent = value.text
        revision = value.revision
        return changed
    }
}
