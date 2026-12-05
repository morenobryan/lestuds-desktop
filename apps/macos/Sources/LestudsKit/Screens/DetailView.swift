// The non-article detail screen (video, paper, book, project). Mirrors detail_view.rs;
// every string and conditional comes from `DetailState`.
import SwiftUI

/// The geometry decisions of the screen, split out so they can be tested.
enum DetailLayout {
    static func isWide(_ width: CGFloat) -> Bool { width >= Layout.detailSideColumnMin }
    static func gap(wide: Bool) -> CGFloat { wide ? 48 : 20 }
    static func horizontalPadding(wide: Bool) -> CGFloat { wide ? 40 : 20 }

    /// The banners, in order: detail error, notice, global error.
    static func banners(_ detail: DetailState) -> [BannerState] {
        var out: [BannerState] = []
        if let text = detail.error { out.append(BannerState(tone: .error, text: text)) }
        if let text = detail.notice { out.append(BannerState(tone: .info, text: text)) }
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
                Text(empty.title).ty(Ty.title)
                Text(empty.message)
                    .ty(Ty.body.with(size: 14, line: 20))
                    .foregroundStyle(Color(hex: p.muted))
            }
            .padding(24)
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
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    HStack {
                        TextButton(label: detail.backLabel, tone: .muted, id: "detail-back") { store.send(.detailBack) }
                            .padding(.leading, -10)
                        Spacer(minLength: 0)
                    }
                    layout(wide: wide)
                    ForEach(Array(DetailLayout.banners(detail).enumerated()), id: \.offset) { _, banner in
                        Banner(tone: banner.tone, text: banner.text)
                    }
                    HintLine(keys: [detail.hint], more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") {
                        store.send(.toggleShortcuts)
                    })
                    .accessibilityIdentifier("detail-hint")
                }
                .padding(.horizontal, DetailLayout.horizontalPadding(wide: wide))
                .padding(.vertical, 24)
                .frame(maxWidth: 1000, alignment: .topLeading)
                .frame(maxWidth: .infinity, alignment: .top)
            }
        }
    }

    @ViewBuilder private func layout(wide: Bool) -> some View {
        if wide {
            HStack(alignment: .top, spacing: DetailLayout.gap(wide: true)) {
                rail(wide: true).frame(width: 260)
                main
            }
        } else {
            VStack(alignment: .leading, spacing: DetailLayout.gap(wide: false)) {
                main
                rail(wide: false)
            }
        }
    }

    private var mediumColour: Color {
        let hex: UInt32 = switch detail.medium {
        case .article: p.article
        case .video: p.video
        case .paper: p.paper
        case .book: p.book
        case .project: p.project
        }
        return Color(hex: hex)
    }

    private var main: some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 8) {
                Caps(label: detail.capsLine, colour: mediumColour)
                Text(detail.title.noHyphenBreak).ty(Ty.heading)
                if let byline = detail.byline {
                    Text(byline).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                }
            }
            HStack(spacing: 2) {
                if detail.actions.openExternal {
                    TextButton(label: detail.openExternalLabel, id: "detail-open-external") {
                        store.send(.detailOpenExternal)
                    }
                }
                if detail.actions.markConsumed {
                    TextButton(label: detail.markConsumedLabel, id: "detail-mark-consumed") {
                        store.send(.detailMarkConsumed)
                    }
                }
                TextButton(label: detail.doneLabel, tone: .text, key: "x", id: "detail-done") { store.send(.completeOpen) }
            }
            .padding(.leading, -10)
            if let card = detail.card { cardView(card) }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private func cardView(_ card: DetailCardState) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(card.title).ty(Ty.section)
            if let progress = card.progress {
                Bar(width: nil, height: 8, fraction: progress.fraction, track: p.inset1)
                Text(progress.label)
                    .ty(Ty.body.with(size: 14, line: 20))
                    .foregroundStyle(Color(hex: p.muted))
            }
            if let help = card.help {
                Text(help).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
            }
            ForEach(Array(card.fields.enumerated()), id: \.offset) { _, field in
                DetailFieldRow(store: store, field: field, focus: focus)
            }
            if let save = card.saveLabel {
                PillButton(label: save, id: "detail-save", fill: true) { store.send(.detailSave) }
            } else if !card.fields.isEmpty {
                // GPUI lays out an empty element where the Save button goes, so the card's
                // last gap (12 pt) is there while the field is not being edited.
                Color.clear.frame(height: 0)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }

    private func rail(wide: Bool) -> some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 0) {
                Caps(label: detail.coverCaps, colour: mediumColour)
                Spacer(minLength: 20)
                Text(detail.title.noHyphenBreak).ty(Ty.section)
                if let byline = detail.byline {
                    Spacer(minLength: 20)
                    Text(byline).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                }
            }
            .padding(24)
            .frame(maxWidth: .infinity, minHeight: wide ? 200 : nil, maxHeight: wide ? 200 : nil, alignment: .topLeading)
            .background(HeroBackground())
            ForEach(Array(detail.metadata.enumerated()), id: \.offset) { _, line in
                HStack(alignment: .top, spacing: 16) {
                    Text(line.label).foregroundStyle(Color(hex: p.muted)).frame(width: 72, alignment: .leading)
                    Text(line.value).frame(maxWidth: .infinity, alignment: .leading)
                }
                .ty(Ty.body.with(size: 14, line: 20))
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
        VStack(alignment: .leading, spacing: 4) {
            Text(field.label).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
            FieldBox(parent: .l1, focused: focused) {
                TextField(
                    "", text: $model.text,
                    prompt: Text(field.placeholder).foregroundStyle(Color(hex: p.muted))
                )
                .textFieldStyle(.plain)
                .focused($focused)
                .onSubmit { store.send(.submit(field.field)) }
                .accessibilityIdentifier("detail-field-\(label)")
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
