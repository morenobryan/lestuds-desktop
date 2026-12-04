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
    static let anyField = FieldId.url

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

    /// Whether the monitor forwards (and swallows) the key. `editing` is the focused native
    /// field, or nil when no text field is first responder.
    static func forward(_ key: KeyEventInfo, editing: FieldId?) -> Bool {
        let command = key.modifiers.command
        if command, key.key == "k" || key.key == "," { return true }
        guard let editing else {
            // Outside a field every key is Rust's, except ⌘-combinations other than ⌘V:
            // ⌘Q, ⌘W, ⌘M and ⌘H stay native.
            return !command || key.key == "v"
        }
        if key.key == "escape" { return true }
        switch editing {
        case .search:
            if key.key == "up" || key.key == "down" { return true }
            return command && (key.key == "t" || key.key == "x")
        case .detail(let field) where field == .page || field == .totalPages:
            return key.key == "tab"
        default:
            return false
        }
    }
}
