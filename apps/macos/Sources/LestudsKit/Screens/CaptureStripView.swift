// The capture strip above Bench and Inbox: `Shell::capture_strip` in main.rs.
import SwiftUI

struct CaptureStripView: View {
    let store: AppStore
    let strip: CaptureStripState
    /// The screen under the strip, so it lines up with that screen's leading edge.
    let screen: Screen
    @State private var width: CGFloat = 1280
    @Environment(\.palette) private var p
    @State private var field = TextFieldModel()
    @State private var rules = CaptureFocus()
    @FocusState private var focused: Bool

    var body: some View {
        HStack {
            HStack(spacing: 8) {
                urlField
                IconButton(symbol: "arrow.down.doc", label: strip.extractHelp, id: "extract") { store.send(.extract) }
                    .accessibilityLabel(strip.extractLabel)
                IconButton(symbol: "arrow.clockwise", label: strip.refreshHelp, id: "refresh") { store.send(.refresh) }
                    .accessibilityLabel(strip.refreshLabel)
                if strip.extracting {
                    Text(strip.extractingLabel).ty(Ty.meta).foregroundStyle(Color(hex: p.starText))
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.leading, Self.leadingInset(screen: screen, width: width))
        .padding(.trailing, 20)
        .padding(.bottom, 4)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .onAppear { sync() }
        .onChange(of: strip) { sync() }
    }

    /// Where the screen below starts its content: the board's page inset on the Bench, and
    /// the Inbox's 40 pt inside its centred 1040 pt column.
    nonisolated static func leadingInset(screen: Screen, width: CGFloat) -> CGFloat {
        switch screen {
        case .bench: BoardLayout.forWidth(width).inset
        default: 40 + max(0, (width - 1040) / 2)
        }
    }

    private var urlField: some View {
        HStack(spacing: 8) {
            TextField(
                "", text: $field.text,
                prompt: Text(strip.placeholder).foregroundStyle(Color(hex: p.muted))
            )
            .textFieldStyle(.plain)
            .focused($focused)
            .onChange(of: field.text) {
                // Only a user edit differs from what this field last sent or adopted.
                if let text = field.edited() { store.send(.setText(field: .url, text: text)) }
            }
            .onSubmit { store.send(.submit(.url)) }
            .accessibilityIdentifier("url-field")
            if field.text.isEmpty { KeyChip(label: "u", kind: .ground) }
            // Return in the field submits too; this is the same action, drawn quietly.
            TextButton(label: strip.addLabel, id: "add-url") { store.send(.capture) }
        }
        .ty(Ty.meta)
        .foregroundStyle(Color(hex: p.text))
        .padding(.leading, 12)
        .padding(.trailing, 4)
        .padding(.vertical, 2)
        .frame(minWidth: 220, idealWidth: 340, maxWidth: 400)
        .frame(minHeight: 34)
        .background {
            let shape = RoundedRectangle(cornerRadius: Radius.sm)
            ZStack {
                if strip.editing {
                    RoundedRectangle(cornerRadius: Radius.sm + 4).fill(Color(hex: p.accent)).padding(-4)
                    RoundedRectangle(cornerRadius: Radius.sm + 2).fill(Color(hex: p.ground)).padding(-2)
                }
                shape.fill(Color(hex: p.inset0))
            }
        }
        .onChange(of: focused) { _, now in
            if rules.focusChanged(to: now, rustEditing: strip.editing) { store.send(.beginEdit(.url)) }
        }
    }

    /// Adopt Rust's text (R9); take focus only when Rust starts an edit.
    private func sync() {
        field.adopt(strip.url, focused: focused)
        if let focus = rules.pushed(editing: strip.editing), focus != focused { focused = focus }
    }
}
