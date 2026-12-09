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
            BoardPopover(corner: Radius.lg) {
                VStack(spacing: 0) {
                    PaletteInput(store: store, palette: palette)
                    BoardRule()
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

/// The palette footer legend: the shared hint style, each key bold and its action regular.
struct PaletteHints: View {
    let hints: [HintState]
    @Environment(\.palette) private var p

    var body: some View {
        Wrap(spacing: HintStyle.spacing, lineSpacing: HintStyle.lineSpacing) {
            ForEach(Array(hints.enumerated()), id: \.offset) { _, hint in
                HintText(hint: hint, style: HintStyle.text, keyColour: Color(hex: p.text))
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(hints.map { [$0.key, $0.action].joined(separator: ", ") }.joined(separator: "; "))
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
            .tint(Color(hex: p.text))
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
                LazyVStack(spacing: 0) {
                    if palette.phase == .results {
                        BoardHead(label: palette.resultsCaps)
                            .frame(height: 36)
                        BoardRule()
                        ForEach(palette.rows, id: \.id) { row in
                            VStack(spacing: 0) {
                                PaletteRow(row: row) { store.send(.searchSelect(row.id)) }
                                BoardRule()
                            }
                            .id(row.id)
                        }
                    } else if let message = palette.message {
                        Text(message).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityIdentifier("palette-message")
                    }
                }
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
    @State private var hover = false

    var body: some View {
        Pressable(id: "search-row-\(row.id)", action: action) {
            VStack(alignment: .leading, spacing: 2) {
                Text(row.title.noHyphenBreak).ty(Ty.body.with(size: 15, line: 22, weight: 600))
                // The meta line in three parts so the lane's swatch sits right before its name.
                HStack(spacing: 0) {
                    if !row.metaLead.isEmpty { Text(row.metaLead) }
                    LaneSwatch(index: row.laneColour, size: 8).padding(.trailing, row.laneColour == nil ? 0 : 5)
                    Text(row.metaLane + row.metaTail)
                }
                .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                .lineLimit(1)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(row.meta)
                PaletteView.snippetText(row.snippetRuns, muted: Color(hex: p.muted), strong: Color(hex: p.text))
                    .ty(Ty.meta)
            }
            .foregroundStyle(Color(hex: p.text))
            .multilineTextAlignment(.leading)
            .padding(.horizontal, 16).padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .modifier(BoardSelectionBackground(selected: row.selected, hover: hover))
            .contentShape(Rectangle())
            .onHover { hover = $0 }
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
            BoardRule()
            if let line = palette.delete?.confirmLine { DeleteConfirmLine(text: line) }
            footerRow
        }
    }

    private var footerRow: some View {
        HStack(spacing: 8) {
            PaletteHints(hints: palette.hints)
                .foregroundStyle(Color(hex: p.muted))
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                if let openLabel = palette.openLabel, let doneLabel = palette.doneLabel {
                    QuietChip(label: openLabel, id: "search-open") { store.send(.searchOpen) }
                    QuietChip(label: doneLabel, id: "search-done") { store.send(.searchDone) }
                    if let delete = palette.delete, let id = palette.rows.first(where: \.selected)?.id {
                        QuietChip(label: delete.label, ink: delete.armed ? p.danger : p.muted, id: "search-delete") {
                            store.send(.deleteItem(id))
                        }
                    }
                }
                QuietChip(label: palette.closeLabel, ink: p.muted, id: "search-close") { store.send(.searchClose) }
            }
        }
        .padding(.horizontal, 20).padding(.vertical, 8)
    }
}
