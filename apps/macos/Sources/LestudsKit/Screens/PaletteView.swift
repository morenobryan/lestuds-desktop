// The ⌘K search palette: a scrim over the window and an L3 overlay card at top 96.
// Everything shown comes from `PaletteState`; keys reach Rust through the root monitor
// (R8): Up/Down/⌘T/⌘X/Escape are forwarded while the field is first responder, and
// Enter is the field's submit.
import SwiftUI

struct PaletteView: View {
    let store: AppStore
    let palette: PaletteState
    @Environment(\.palette) private var p

    var body: some View {
        ZStack(alignment: .top) {
            // The scrim blocks clicks to the screen beneath; it does not close (as GPUI).
            Color(hex: p.scrim).opacity(p.scrimAlpha)
                .contentShape(Rectangle())
                .onTapGesture {}
                .accessibilityHidden(true)
            Overlay {
                VStack(spacing: 0) {
                    PaletteInput(store: store, palette: palette)
                    // The one hairline the depth rule allows besides "Other lanes".
                    Rectangle().fill(Color(hex: p.hairline)).frame(height: 1).padding(.horizontal, 12)
                    PaletteList(store: store, palette: palette)
                    PaletteMessages(palette: palette)
                    PaletteFooter(store: store, palette: palette)
                }
                .clipShape(RoundedRectangle(cornerRadius: Radius.xl))
            }
            .frame(maxWidth: 640)
            .padding(.top, 96)
            .accessibilityIdentifier("palette")
        }
    }
}

extension PaletteView {
    /// The match fragment as one `Text`: hits semibold in the strong colour, the rest muted.
    nonisolated static func snippetText(_ runs: [SnippetRunState], muted: Color, strong: Color) -> Text {
        var out = AttributedString()
        for run in runs {
            let style = run.hit ? Ty.meta.with(weight: 600) : Ty.meta
            var piece = AttributedString(run.text)
            piece.font = .custom(style.postScriptName, fixedSize: style.size)
            piece.foregroundColor = run.hit ? strong : muted
            out.append(piece)
        }
        return Text(out)
    }
}

/// The palette footer legend: each key bold, its action regular, hints joined by a middle dot.
struct PaletteHints: View {
    let hints: [HintState]

    var body: some View {
        Text(Self.joined(hints))
            .lineHeight(.exact(points: 18))
            .accessibilityLabel(hints.map { [$0.key, $0.action].joined(separator: ", ") }.joined(separator: "; "))
    }

    nonisolated static func joined(_ hints: [HintState]) -> AttributedString {
        let style = Ty.meta.with(size: 12, line: 18, weight: 400)
        var out = AttributedString()
        for (index, hint) in hints.enumerated() {
            if index > 0 {
                var divider = AttributedString(" · ")
                divider.font = .custom(style.postScriptName, fixedSize: style.size)
                out += divider
            }
            out += HintText.attributed(hint, style: style)
        }
        return out
    }
}

struct PaletteInput: View {
    let store: AppStore
    let palette: PaletteState
    @Environment(\.palette) private var p
    @State private var model = TextFieldModel()
    @FocusState private var focused: Bool
    @State private var selection: TextSelection?

    var body: some View {
        HStack(spacing: 12) {
            TextField(
                "", text: $model.text, selection: $selection,
                prompt: Text(palette.placeholder).foregroundStyle(Color(hex: p.muted))
            )
            .textFieldStyle(.plain)
            .ty(Ty.body.with(size: 18, line: 26, weight: 500))
            .foregroundStyle(Color(hex: p.text))
            .tint(Color(hex: p.accent))
            .focused($focused)
            .onSubmit { store.send(.submit(.search)) }
            .accessibilityIdentifier("palette-field")
            if !palette.countLabel.isEmpty {
                Text(palette.countLabel).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
            }
            KeyChip(label: palette.escLabel, kind: .card)
        }
        .padding(.horizontal, 20)
        .frame(height: 60)
        .onAppear {
            model.adopt(palette.query, focused: false)
            focused = true
            caretToEnd()
        }
        // Rust's text wins only when its revision rose (R9); typed text goes up as it is.
        .onChange(of: palette.query) { _, value in
            if model.adopt(value, focused: focused) { caretToEnd() }
        }
        .onChange(of: model.text) {
            if let text = model.edited() { store.send(.setText(field: .search, text: text)) }
        }
        // The field stays focused while the palette is open.
        .onChange(of: focused) { _, now in
            if !now { focused = true }
            caretToEnd()
        }
    }

    /// GPUI keeps the caret at the end of the query; AppKit would select all on focus.
    private func caretToEnd() {
        selection = TextSelection(insertionPoint: model.text.endIndex)
    }
}

struct PaletteList: View {
    let store: AppStore
    let palette: PaletteState
    @Environment(\.palette) private var p
    @State private var contentHeight: CGFloat = 0

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 2) {
                    if palette.phase == .results {
                        Caps(label: palette.resultsCaps, colour: Color(hex: p.muted))
                            .padding(.horizontal, 12).padding(.top, 10).padding(.bottom, 4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        ForEach(palette.rows, id: \.id) { row in
                            PaletteRow(row: row) { store.send(.searchSelect(row.id)) }
                                .id(row.id)
                        }
                    } else if let message = palette.message {
                        Text(message).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityIdentifier("palette-message")
                    }
                }
                .padding(.horizontal, 8).padding(.top, 4).padding(.bottom, 10)
                .onGeometryChange(for: CGFloat.self, of: { $0.size.height }) { contentHeight = $0 }
            }
            .frame(height: min(contentHeight, 360))
            .onChange(of: palette.rows.first(where: \.selected)?.id) { _, id in
                if let id { proxy.scrollTo(id) }
            }
        }
    }
}

private struct PaletteRow: View {
    let row: PaletteRowState
    let action: () -> Void
    @Environment(\.palette) private var p

    var body: some View {
        ListRow(id: "search-row-\(row.id)", selected: row.selected, action: action) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title.noHyphenBreak).ty(Ty.title)
                Text(row.meta).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                PaletteView.snippetText(row.snippetRuns, muted: Color(hex: p.muted), strong: Color(hex: p.text))
                    .ty(Ty.meta)
            }
            .foregroundStyle(Color(hex: p.text))
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 12).padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct PaletteMessages: View {
    let palette: PaletteState
    var body: some View {
        // GPUI always lays this block out, so its 8 pt of bottom padding is there when empty.
        VStack(spacing: 4) {
            if let error = palette.error { Banner(tone: .error, text: error) }
            if let notice = palette.notice { Banner(tone: palette.noticeTone, text: notice) }
        }
        .padding(.horizontal, 12).padding(.bottom, 8)
    }
}

struct PaletteFooter: View {
    let store: AppStore
    let palette: PaletteState
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let line = palette.delete?.confirmLine { DeleteConfirmLine(text: line) }
            footerRow
        }
        .background(Color(hex: p.inset1))
    }

    private var footerRow: some View {
        HStack(spacing: 8) {
            PaletteHints(hints: palette.hints)
                .foregroundStyle(Color(hex: p.muted))
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                if let openLabel = palette.openLabel, let doneLabel = palette.doneLabel {
                    TextButton(label: openLabel, id: "search-open") { store.send(.searchOpen) }
                    TextButton(label: doneLabel, tone: .text, id: "search-done") { store.send(.searchDone) }
                    if let delete = palette.delete, let id = palette.rows.first(where: \.selected)?.id {
                        DeleteButton(control: delete, id: "search-delete") { store.send(.deleteItem(id)) }
                    }
                }
                TextButton(label: palette.closeLabel, tone: .muted, id: "search-close") { store.send(.searchClose) }
            }
        }
        .padding(.horizontal, 20).padding(.vertical, 8)
    }
}
