// R9: Swift owns a native field's text while it is focused and adopts Rust's text only
// when `revision` increases.
struct TextFieldModel: Equatable, Sendable {
    var text: String
    private(set) var revision: UInt64

    init(text: String = "", revision: UInt64 = 0) {
        self.text = text
        self.revision = revision
    }

    /// True when Rust's text replaced the local text (so a caret needs placing).
    @discardableResult
    mutating func adopt(_ value: TextValue, focused: Bool) -> Bool {
        guard !focused || value.revision > revision else { return false }
        let changed = text != value.text
        text = value.text
        revision = value.revision
        return changed
    }
}
