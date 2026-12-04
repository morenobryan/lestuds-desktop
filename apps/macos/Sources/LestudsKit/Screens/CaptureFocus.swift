// The capture strip's focus rules, kept pure so they can be tested.
/// Who owns first responder for the URL field, and what to tell Rust.
struct CaptureFocus: Equatable, Sendable {
    /// Whether the native field currently has focus.
    var focused = false
    private var lastEditing = false

    /// Rust pushed a strip. Focus is driven from Rust only when `editing` goes false to
    /// true; any other push leaves the user's focus alone. Returns the focus to apply.
    mutating func pushed(editing: Bool) -> Bool? {
        defer { lastEditing = editing }
        if editing && !lastEditing && !focused { return true }
        if !editing && lastEditing && focused { return false }
        return nil
    }

    /// The native field gained or lost focus. Returns true when Rust should be told
    /// `beginEdit`: on the focus-gain edge, unless Rust already is editing.
    mutating func focusChanged(to now: Bool, rustEditing: Bool) -> Bool {
        let gained = now && !focused
        focused = now
        return gained && !rustEditing
    }
}
