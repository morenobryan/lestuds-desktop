// The capture strip above Bench and Inbox: `Shell::capture_strip` in main.rs.
import SwiftUI

struct CaptureStripView: View {
    let store: AppStore
    let strip: CaptureStripState
    @Environment(\.palette) private var p
    @State private var field = TextFieldModel()
    @State private var rules = CaptureFocus()
    @FocusState private var focused: Bool

    var body: some View {
        HStack {
            HStack(spacing: 8) {
                urlField
                PillButton(label: strip.addLabel, id: "add-url") { store.send(.capture) }
                PillButton(label: strip.extractLabel, id: "extract") { store.send(.extract) }
                PillButton(label: strip.refreshLabel, id: "refresh") { store.send(.refresh) }
                if strip.extracting {
                    Text(strip.extractingLabel).ty(Ty.meta).foregroundStyle(Color(hex: p.starText))
                }
            }
            .frame(maxWidth: 880, alignment: .leading)
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 20)
        .padding(.bottom, 4)
        .onAppear { sync() }
        .onChange(of: strip) { sync() }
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
            KeyChip(label: "u", kind: .ground)
        }
        .ty(Ty.meta)
        .foregroundStyle(Color(hex: p.text))
        .padding(.horizontal, 12)
        .padding(.vertical, 4)
        .frame(width: 300)
        .frame(minHeight: 32)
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
