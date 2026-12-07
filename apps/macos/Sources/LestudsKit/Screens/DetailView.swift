// The non-article detail screen (video, paper, book, project). Mirrors detail_view.rs;
// every string and conditional comes from `DetailState`.
import SwiftUI

/// The geometry decisions of the screen, split out so they can be tested.
enum DetailLayout {
    static func isWide(_ width: CGFloat) -> Bool { width >= Layout.detailSideColumnMin }
    static func gap(wide: Bool) -> CGFloat { wide ? 48 : 20 }

    /// The banners, in order: detail error, notice, global error.
    static func banners(_ detail: DetailState) -> [BannerState] {
        var out: [BannerState] = []
        if let text = detail.error { out.append(BannerState(tone: .error, text: text)) }
        if let text = detail.notice { out.append(BannerState(tone: detail.noticeTone, text: text)) }
        if let text = detail.globalError { out.append(BannerState(tone: .error, text: text)) }
        return out
    }
}

struct DetailScreen: View {
    let store: AppStore
    let detail: DetailState?
    @Environment(\.palette) private var p

    var body: some View {
        if let detail {
            DetailContent(store: store, detail: detail, focus: store.state?.focus)
        } else if let empty = store.state?.detailEmpty {
            VStack(alignment: .leading, spacing: 8) {
                Text(empty.title).ty(Ty.board)
                Text(empty.message)
                    .ty(Ty.body.with(size: 14, line: 20))
                    .foregroundStyle(Color(hex: p.muted))
            }
            .padding(.horizontal, 48).padding(.top, 28)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .accessibilityIdentifier("detail-empty")
        }
    }
}

private struct DetailContent: View {
    let store: AppStore
    let detail: DetailState
    let focus: FieldId?
    @Environment(\.palette) private var p

    var body: some View {
        GeometryReader { geometry in
            let wide = DetailLayout.isWide(geometry.size.width)
            let tier = BoardTier.forWidth(geometry.size.width)
            VStack(spacing: 0) {
                topBar(tier: tier)
                BoardRule()
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        if let line = detail.delete.confirmLine { DeleteConfirmLine(text: line).padding(.horizontal, -16) }
                        ForEach(Array(DetailLayout.banners(detail).enumerated()), id: \.offset) { _, banner in
                            Banner(tone: banner.tone, text: banner.text)
                        }
                        layout(wide: wide)
                    }
                    .padding(.horizontal, tier.inset)
                    .padding(.top, 28).padding(.bottom, 40)
                    .frame(maxWidth: 1400, alignment: .topLeading)
                    .frame(maxWidth: .infinity, alignment: .top)
                }
                HintLine(
                    keys: detail.hints,
                    more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") { store.send(.toggleShortcuts) },
                    pinned: true, inset: tier.inset)
                    .background(Color(hex: p.ground))
                    .accessibilityIdentifier("detail-hint")
            }
        }
    }

    // MARK: Top bar

    /// The Reader's pattern: back on the left, the item's actions as chips on the right. The
    /// chips carry their keys only while the keys work; while a field is edited they say words.
    private func topBar(tier: BoardTier) -> some View {
        HStack(spacing: 12) {
            TextButton(label: detail.backLabel, tone: .muted, id: "detail-back") { store.send(.detailBack) }
                .padding(.leading, -10)
            Spacer(minLength: 12)
            ViewThatFits(in: .horizontal) {
                actions(keyOnly: tier.keyOnlyActions)
                actions(keyOnly: true)
            }
        }
        .padding(.horizontal, tier.inset)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(hex: p.ground))
    }

    private func actions(keyOnly: Bool) -> some View {
        HStack(spacing: 6) {
            if detail.actions.openExternal {
                chip(detail.openExternalHint, label: detail.openExternalLabel, keyOnly: keyOnly, id: "detail-open-external") {
                    store.send(.detailOpenExternal)
                }
            }
            if detail.actions.markConsumed {
                chip(detail.markConsumedHint, label: detail.markConsumedLabel, keyOnly: keyOnly, id: "detail-mark-consumed") {
                    store.send(.detailMarkConsumed)
                }
            }
            chip(detail.doneHint, label: detail.doneLabel, keyOnly: keyOnly, id: "detail-done") { store.send(.completeOpen) }
            chip(
                detail.deleteHint, label: detail.delete.label, keyOnly: keyOnly && !detail.delete.armed,
                ink: detail.delete.armed ? p.danger : nil, id: "detail-delete"
            ) { store.send(.deleteItem(detail.id)) }
        }
    }

    @ViewBuilder private func chip(
        _ hint: HintState, label: String, keyOnly: Bool, ink: UInt32? = nil, id: String,
        action: @escaping () -> Void
    ) -> some View {
        if detail.keysLive {
            ActionChip(hint: hint, label: label, keyOnly: keyOnly, ink: ink, id: id, action: action)
        } else {
            QuietChip(label: label, ink: ink, id: id, action: action)
        }
    }

    // MARK: Body

    @ViewBuilder private func layout(wide: Bool) -> some View {
        if wide {
            HStack(alignment: .top, spacing: DetailLayout.gap(wide: true)) {
                main
                rail.frame(width: 260)
            }
        } else {
            VStack(alignment: .leading, spacing: DetailLayout.gap(wide: false)) {
                main
                rail
            }
        }
    }

    private var main: some View {
        VStack(alignment: .leading, spacing: 28) {
            VStack(alignment: .leading, spacing: 8) {
                Text(detail.title.noHyphenBreak).ty(Ty.board)
                    .foregroundStyle(Color(hex: p.text))
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(detail.metaLine).ty(Ty.meta.with(weight: 500)).foregroundStyle(Color(hex: p.muted))
                if let byline = detail.byline {
                    Text(byline).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                }
            }
            if let card = detail.card { cardView(card) }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    /// The medium's editor as a ruled section: a caps head, a help line, then a definition
    /// table of the fields, each an underlined input.
    private func cardView(_ card: DetailCardState) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardSectionHead(label: card.title)
            if let help = card.help {
                Text(help).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                    .padding(.bottom, 12)
            }
            if let progress = card.progress {
                BoardProgress(fraction: progress.fraction).padding(.top, 2)
                Text(progress.label).ty(Ty.body.with(size: 14, line: 20)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.muted))
                    .padding(.top, 8).padding(.bottom, 16)
            }
            BoardRule()
            ForEach(Array(card.fields.enumerated()), id: \.offset) { _, field in
                DetailFieldRow(store: store, field: field, focus: focus)
            }
            if let save = card.saveLabel, let hint = card.saveHint {
                FilledChip(hint: hint, label: save, keyOnly: false, id: "detail-save") { store.send(.detailSave) }
                    .padding(.top, 16)
            }
        }
    }

    /// The rail: a ruled column of definitions, lane through progress.
    private var rail: some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardRule()
            ForEach(Array(detail.metadata.enumerated()), id: \.offset) { _, line in
                BoardDefinition(label: line.label, labelWidth: 88) {
                    HStack(spacing: 6) {
                        LaneSwatch(index: line.colour)
                        Text(line.value).ty(Ty.body.with(size: 14, line: 20)).monospacedDigit()
                            .foregroundStyle(Color(hex: p.text))
                    }
                }
            }
        }
    }
}

/// One native field. Swift owns the text while focused (R9); Rust's text is adopted when
/// its revision rises.
private struct DetailFieldRow: View {
    let store: AppStore
    let field: DetailFieldState
    let focus: FieldId?
    @Environment(\.palette) private var p
    @State private var model = TextFieldModel()
    @FocusState private var focused: Bool

    var body: some View {
        BoardDefinition(label: field.label, labelWidth: 112, alignment: .top) {
            VStack(alignment: .leading, spacing: 6) {
                // A ruled input: no box, an underline that thickens and brightens in focus.
                TextField(
                    "", text: $model.text,
                    prompt: Text(field.placeholder).foregroundStyle(Color(hex: p.muted))
                )
                .textFieldStyle(.plain)
                .ty(Ty.body.with(size: 15, line: 22, weight: 500))
                .foregroundStyle(Color(hex: p.text))
                .tint(Color(hex: p.text))
                .focused($focused)
                .onSubmit { store.send(.submit(field.field)) }
                .padding(.bottom, 4)
                .overlay(alignment: .bottom) {
                    Rectangle().fill(Color(hex: focused ? p.text : p.outline))
                        .frame(height: focused ? 2 : 1)
                }
                .accessibilityIdentifier("detail-field-\(label)")
                .accessibilityLabel(field.label)
                if let caption = field.caption {
                    Text(caption).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                }
            }
        }
        .onAppear {
            model.adopt(field.value, focused: false)
            focused = focus == field.field
        }
        .onChange(of: field.value) { _, value in model.adopt(value, focused: focused) }
        .onChange(of: model.text) {
            if let text = model.edited() { store.send(.setText(field: field.field, text: text)) }
        }
        .onChange(of: focus) { _, new in focused = new == field.field }
        .onChange(of: focused) { _, now in
            if now, focus != field.field { store.send(.beginEdit(field.field)) }
            if !now { model.adopt(field.value, focused: true) }
        }
    }

    private var label: String {
        if case .detail(let id) = field.field { return id.rawValue }
        return field.label
    }
}
