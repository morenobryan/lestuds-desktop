// The capture field in the title bar, beside Search, on the Bench and Inbox (Rust gates it).
// `u` focuses it, Return adds, Esc leaves; import and refresh are icon buttons beside it.
import SwiftUI

struct TitleCapture: View {
    let store: AppStore
    let strip: CaptureStripState
    /// The room the bar has left: below this the field shrinks and the progress word drops.
    var roomy = true
    @Environment(\.palette) private var p
    @State private var field = TextFieldModel()
    @State private var rules = CaptureFocus()
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 4) {
            urlField
            IconButton(symbol: "arrow.down.doc", label: strip.extractHelp, tone: strip.extracting ? .accent : .muted, id: "extract") {
                store.send(.extract)
            }
            .accessibilityLabel(strip.extractLabel)
            IconButton(symbol: "arrow.clockwise", label: strip.refreshHelp, id: "refresh") { store.send(.refresh) }
                .accessibilityLabel(strip.refreshLabel)
            if strip.extracting && roomy {
                Text(strip.extractingLabel).ty(Ty.meta).foregroundStyle(Color(hex: p.starText)).lineLimit(1).fixedSize()
            }
        }
        .onAppear { sync() }
        .onChange(of: strip) { sync() }
    }

    private var urlField: some View {
        HStack(spacing: 8) {
            MediumMenu(store: store, strip: strip, roomy: roomy)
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
            // Return in the field submits too; this is the same action, drawn quietly, and
            // only once there is something to add.
            if !field.text.isEmpty { TextButton(label: strip.addLabel, id: "add-url") { store.send(.capture) } }
        }
        .ty(Ty.meta)
        .foregroundStyle(Color(hex: p.text))
        .padding(.leading, 10)
        .padding(.trailing, 6)
        .frame(minWidth: 110, idealWidth: 220, maxWidth: 280)
        .frame(height: 30)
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

    /// The SF Symbol for each capture kind, shared by the menu face and its items.
    static func symbol(for medium: Medium) -> String {
        switch medium {
        case .article: "doc.text"
        case .paper: "doc.richtext"
        case .video: "play.rectangle"
        case .book: "book.closed"
        case .project: "square.stack.3d.up"
        }
    }

    /// Adopt Rust's text (R9); take focus only when Rust starts an edit.
    private func sync() {
        field.adopt(strip.url, focused: focused)
        if let focus = rules.pushed(editing: strip.editing), focus != focused { focused = focus }
    }
}

/// The kind menu at the field's leading edge: what the next capture is saved as. An article
/// shows only its icon; any other kind also shows its name, since it is the exception and
/// Rust resets it to Article after each capture.
private struct MediumMenu: View {
    let store: AppStore
    let strip: CaptureStripState
    let roomy: Bool
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        let chosen = strip.mediums.first { $0.medium == strip.medium }
        Menu {
            Picker(strip.mediumHelp, selection: Binding(
                get: { strip.medium },
                set: { store.send(.setCaptureMedium($0)) }
            )) {
                ForEach(strip.mediums, id: \.medium) { option in
                    Label(option.label, systemImage: TitleCapture.symbol(for: option.medium)).tag(option.medium)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            HStack(spacing: 3) {
                Image(systemName: TitleCapture.symbol(for: strip.medium))
                    .font(.system(size: 12, weight: .semibold))
                if strip.medium != .article, roomy, let chosen {
                    Text(chosen.label).ty(Ty.meta).lineLimit(1).fixedSize()
                }
                Image(systemName: "chevron.down").font(.system(size: 8, weight: .bold))
            }
            .foregroundStyle(Color(hex: strip.medium == .article && !hover ? p.muted : p.text))
            .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .onHover { hover = $0 }
        .tooltip(strip.mediumHelp)
        .accessibilityLabel(strip.mediumHelp)
        .accessibilityValue(chosen?.label ?? "")
        .accessibilityIdentifier("capture-medium")
    }
}
