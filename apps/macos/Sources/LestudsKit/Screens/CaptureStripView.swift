// The capture strip above Bench and Inbox: `Shell::capture_strip` in main.rs.
import SwiftUI

struct CaptureStripView: View {
    let store: AppStore
    let strip: CaptureStripState
    @Environment(\.palette) private var p
    @State private var field = TextFieldModel()
    @FocusState private var focused: Bool

    var body: some View {
        HStack {
            HStack(spacing: 8) {
                urlField
                PillButton(label: "Add", id: "add-url") { store.send(.capture) }
                PillButton(label: "Extract", id: "extract") { store.send(.extract) }
                PillButton(label: "Refresh", id: "refresh") { store.send(.refresh) }
                if strip.extracting {
                    Text("extracting…").ty(Ty.meta).foregroundStyle(Color(hex: p.starText))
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
            .onChange(of: field.text) { _, text in
                // Only a user edit differs from what Rust last said.
                if text != strip.url.text { store.send(.setText(field: .url, text: text)) }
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
        .contentShape(Rectangle())
        .onTapGesture { store.send(.beginEdit(.url)) }
    }

    /// Adopt Rust's text (R9) and follow its editing flag for first responder.
    private func sync() {
        field.adopt(strip.url, focused: focused)
        if strip.editing != focused { focused = strip.editing }
    }
}
