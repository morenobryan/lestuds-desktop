// R8: key naming and the forwarding decision. Pure functions; the shell's single
// `NSEvent` monitor calls them, and Rust's controller routes what is forwarded.
import AppKit

/// One key press, already named.
struct KeyEventInfo: Equatable, Sendable {
    var key: String
    var modifiers = Modifiers()
    var isRepeat = false
}

enum KeyMap {
    /// Stands for a native field whose Rust identity is unknown: only Escape and the
    /// always-forwarded combinations apply.
    static let anyField = FieldId.newLane

    /// The name GPUI delivered: `key_char`, else the key name. Nil when the key has no name.
    static func name(
        keyCode: UInt16, characters: String?, ignoringModifiers: String?, flags: NSEvent.ModifierFlags
    ) -> String? {
        switch keyCode {
        case 53: return "escape"
        case 36, 76: return "enter"
        case 51: return "backspace"
        case 117: return "delete"
        case 48: return "tab"
        case 126: return "up"
        case 125: return "down"
        case 116: return "pageup"
        case 121: return "pagedown"
        case 115: return "home"
        case 119: return "end"
        case 123: return "left"
        case 124: return "right"
        default: break
        }
        let held = flags.intersection([.command, .control, .option])
        guard let source = held.isEmpty ? characters : ignoringModifiers else { return nil }
        let text = held.isEmpty ? source : source.lowercased()
        return isPrintable(text) ? text : nil
    }

    /// One printable character: not empty, no control or function-key private-use scalars.
    private static func isPrintable(_ text: String) -> Bool {
        guard text.count == 1, let scalar = text.unicodeScalars.first else { return false }
        if scalar.properties.generalCategory == .control { return false }
        return !(0xF700...0xF8FF).contains(scalar.value)
    }

    /// ⌘←, which Rust routes back to the list from the reader or an item screen.
    static let back = KeyEventInfo(key: "left", modifiers: Modifiers(command: true))

    /// The mouse's back side button: AppKit numbers it 3 (left 0, right 1, middle 2).
    static func isBackButton(_ buttonNumber: Int) -> Bool { buttonNumber == 3 }

    /// A page swipe goes back when it moves right: Logi Options+ "Back" and the trackpad's
    /// page swipe arrive as `.swipe` events with `deltaX` 1, a forward swipe with -1.
    static func isSwipeBack(deltaX: CGFloat) -> Bool { deltaX > 0 }

    /// Where a two-finger scroll gesture stands: undecided until it first moves.
    enum ScrollSwipe: Equatable {
        case idle, undecided, horizontal, vertical

        /// The next state after a scroll event's phase and deltas; `.horizontal` once is
        /// the moment to start swipe tracking.
        func next(began: Bool, ended: Bool, deltaX: CGFloat, deltaY: CGFloat) -> Self {
            if ended { return .idle }
            let current = began ? Self.undecided : self
            guard current == .undecided, deltaX != 0 || deltaY != 0 else {
                return current == .horizontal ? .vertical : current
            }
            return abs(deltaX) > abs(deltaY) ? .horizontal : .vertical
        }
    }

    /// ⌘[ outside a text field is the macOS back shortcut; it becomes ⌘← (Rust decides).
    /// Many mouse utilities send it for the back button.
    static func alias(_ key: KeyEventInfo, editing: FieldId?) -> KeyEventInfo {
        let modifiers = key.modifiers
        guard editing == nil, key.key == "[", modifiers.command, !modifiers.shift,
            !modifiers.alt, !modifiers.control
        else { return key }
        return KeyEventInfo(key: back.key, modifiers: back.modifiers, isRepeat: key.isRepeat)
    }

    /// Whether the monitor forwards (and swallows) the key. `editing` is the focused native
    /// field, or nil when no text field is first responder.
    static func forward(_ key: KeyEventInfo, editing: FieldId?) -> Bool {
        let command = key.modifiers.command
        if command, key.key == "k" || key.key == "," { return true }
        guard let editing else {
            // Page and edge keys scroll; only the Reader claims them (AppStore.handle),
            // anywhere else they stay native.
            if ReaderScrollStep.pagingKeys.contains(key.key) { return false }
            // Outside a field every key is Rust's, except ⌘-combinations other than ⌘V and
            // ⌘Z (undo): ⌘Q, ⌘W, ⌘M and ⌘H stay native.
            if command, key.key == "z" { return !key.modifiers.shift }
            // ⌘← goes back to the list from the reader or an item screen (Rust decides); in a
            // text field it stays native and moves the caret.
            if command, key.key == "left" { return true }
            return !command || key.key == "v"
        }
        if key.key == "escape" { return true }
        switch editing {
        case .search:
            if key.key == "up" || key.key == "down" { return true }
            return command && (key.key == "t" || key.key == "x" || key.key == "backspace")
        case .detail(let field) where field == .page || field == .totalPages:
            return key.key == "tab"
        case .add:
            // ⌘Return saves from anywhere in the sheet, including the description, where
            // plain Return is a newline.
            return command && key.key == "enter"
        default:
            return false
        }
    }
}
