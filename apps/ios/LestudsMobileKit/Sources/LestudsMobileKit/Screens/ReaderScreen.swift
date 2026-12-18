// The reader: the stored article rendered natively in Newsreader, with the position restored
// and saved, bars that hide while you read, and Done, Open original and text settings.
import LestudsCommon
import SwiftUI

private struct ScrollMetrics: Equatable {
    var offset: CGFloat
    var content: CGFloat
    var viewport: CGFloat

    var fraction: Double {
        let range = max(1, content - viewport)
        return Double(min(1, max(0, offset / range)))
    }
}

struct ReaderScreen: View {
    let id: String
    @Environment(AppModel.self) private var model
    @Environment(\.palette) private var p
    @State private var document: ReaderDocument?
    @State private var failure: String?
    @State private var position = ScrollPosition()
    @State private var restored = false
    @State private var barsHidden = false
    @State private var lastOffset: CGFloat = 0
    @State private var fraction = 0.0
    @State private var savedFraction = 0.0
    @State private var saveTask: Task<Void, Never>?
    /// A debounced save wrote progress that the bench and widget have not shown yet.
    @State private var progressUnshown = false
    @State private var showSettings = false

    var body: some View {
        Group {
            if let document {
                content(document)
            } else if let failure {
                ContentUnavailableView {
                    Label("Can't open this article", systemImage: "doc.text")
                } description: {
                    Text(failure)
                } actions: {
                    Button("Show details") { model.pop(); model.push(.item(id)) }
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Color(hex: p.ground))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(barsHidden ? .hidden : .visible, for: .navigationBar)
        .toolbarVisibility(.hidden, for: .tabBar)
        .toolbar { toolbar }
        .task(id: id) { await load() }
        .onDisappear { Task { await leave() } }
        .animation(.easeInOut(duration: 0.2), value: barsHidden)
        .statusBarHidden(barsHidden)
    }

    // MARK: Document

    @ViewBuilder private func content(_ document: ReaderDocument) -> some View {
        let settings = document.settings
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                ReaderHeader(document: document)
                    .padding(.bottom, 24)
                if document.hasContent {
                    BlockStack(blocks: document.blocks, settings: settings)
                    if let end = document.endLine {
                        ReaderEnd(line: end) { Task { await finish() } }
                            .padding(.top, 36)
                    }
                } else {
                    Text(document.emptyMessage ?? "This article has no saved text yet.")
                        .ty(Ty.body.with(size: 17), relativeTo: .body)
                        .foregroundStyle(Color(hex: p.muted))
                }
            }
            .frame(maxWidth: settings.columnPoints, alignment: .leading)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 22)
            .padding(.top, 8)
            .padding(.bottom, 80)
        }
        .scrollPosition($position)
        .scrollIndicators(.hidden)
        .onScrollGeometryChange(for: ScrollMetrics.self) { geometry in
            ScrollMetrics(
                offset: geometry.contentOffset.y + geometry.contentInsets.top,
                content: geometry.contentSize.height,
                viewport: geometry.containerSize.height - geometry.contentInsets.top - geometry.contentInsets.bottom)
        } action: { _, metrics in
            scrolled(metrics, restore: document.restoreFraction)
        }
        .onTapGesture { barsHidden.toggle() }
        .accessibilityAction(named: "Show or hide controls") { barsHidden.toggle() }
    }

    private func scrolled(_ metrics: ScrollMetrics, restore: Double) {
        if !restored {
            guard metrics.content > metrics.viewport + 1 || restore == 0 else { return }
            restored = true
            if restore > 0.001 {
                position.scrollTo(y: CGFloat(restore) * (metrics.content - metrics.viewport))
                fraction = restore
                savedFraction = restore
                lastOffset = CGFloat(restore) * (metrics.content - metrics.viewport)
            }
            return
        }
        let delta = metrics.offset - lastOffset
        if metrics.offset < 24 {
            barsHidden = false
        } else if delta > 14 {
            barsHidden = true
        } else if delta < -14 {
            barsHidden = false
        }
        if abs(delta) > 14 || metrics.offset < 24 { lastOffset = metrics.offset }
        fraction = metrics.fraction
        saveTask?.cancel()
        saveTask = Task {
            try? await Task.sleep(for: .seconds(1))
            guard !Task.isCancelled else { return }
            await save(final: false)
        }
    }

    private func save(final: Bool) async {
        saveTask?.cancel()
        guard restored, abs(fraction - savedFraction) > 0.002 else { return }
        savedFraction = fraction
        if final {
            if await model.perform(.saveProgress(id, fraction: fraction), announce: false) != nil { progressUnshown = false }
        } else {
            // Saving while reading must not redraw the bench under the reader: tell sync, and
            // refresh the bench and widget once, when the reader goes away (`leave`).
            _ = await model.query(.saveProgress(id, fraction: fraction))
            progressUnshown = true
            model.localDataChanged()
        }
    }

    /// The reader went away: save what is left, and show the progress saved on the way.
    private func leave() async {
        await save(final: true)
        if progressUnshown {
            progressUnshown = false
            model.changed()
        }
    }

    private func load() async {
        switch await model.query(.reader(id)) {
        case .reader(let value):
            document = value
            failure = nil
        case .error(let message):
            failure = message
        default:
            failure = "The reader could not open this item."
        }
    }

    private func finish() async {
        await save(final: false)
        if await model.complete(id) { model.pop() }
    }

    // MARK: Toolbar

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItem(placement: .confirmationAction) {
            Button { Task { await finish() } } label: { Label("Done", systemImage: "checkmark") }
                .accessibilityLabel("Mark done")
        }
        ToolbarItemGroup(placement: .topBarTrailing) {
            Button { showSettings = true } label: { Image(systemName: "textformat.size") }
                .accessibilityLabel("Text settings")
                .popover(isPresented: $showSettings) {
                    if let settings = model.settings, let document {
                        ReaderSettingsPopover(settings: settings, current: document.settings) {
                            await model.perform(.setReaderSettings(fontSize: $0, lineWidth: $1), announce: false)
                            await load()
                        }
                        .presentationCompactAdaptation(.popover)
                        .lestudsTheme()
                    }
                }
            if document?.url != nil {
                Button { model.openLink(document?.url) } label: { Image(systemName: "safari") }
                    .accessibilityLabel("Open original")
            }
        }
    }
}

private struct ReaderHeader: View {
    let document: ReaderDocument
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let lane = document.lane {
                HStack(spacing: 8) {
                    LaneDot(slot: document.laneColour)
                    CapsLabel(lane)
                }
            }
            Text(document.title)
                .font(.custom("NewsreaderRoman-SemiBold", size: 32, relativeTo: .largeTitle))
                .tracking(-0.4)
                .foregroundStyle(Color(hex: p.text))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text(document.metaLine)
                .ty(Ty.meta, relativeTo: .footnote)
                .foregroundStyle(Color(hex: p.muted))
        }
    }
}

private struct ReaderEnd: View {
    let line: String
    let done: () -> Void
    @Environment(\.palette) private var p

    var body: some View {
        VStack(spacing: 16) {
            Rectangle().fill(Color(hex: p.hairline)).frame(height: 1)
            Text(line).ty(Ty.caps, relativeTo: .caption).foregroundStyle(Color(hex: p.muted))
            Button(action: done) {
                Label("Mark done", systemImage: "checkmark")
                    .ty(Ty.label.with(size: 16), relativeTo: .headline)
                    .frame(minWidth: 160, minHeight: 28)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
        }
        .frame(maxWidth: .infinity)
    }
}

private struct ReaderSettingsPopover: View {
    let settings: SettingsData
    let current: ReaderSettings
    let apply: (String?, String?) async -> Void
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Text size").ty(Ty.caps, relativeTo: .caption).foregroundStyle(Color(hex: p.muted))
            segmented(settings.fontOptions, current: current.fontSize) { await apply($0, nil) }
            Text("Line width").ty(Ty.caps, relativeTo: .caption).foregroundStyle(Color(hex: p.muted))
            segmented(settings.widthOptions, current: current.lineWidth) { await apply(nil, $0) }
        }
        .padding(20)
        .frame(minWidth: 280)
    }

    private func segmented(_ options: [ReaderOption], current: String, pick: @escaping (String) async -> Void) -> some View {
        Picker("", selection: Binding(get: { current }, set: { value in Task { await pick(value) } })) {
            ForEach(options) { Text($0.label).tag($0.value) }
        }
        .pickerStyle(.segmented)
    }
}

// MARK: Blocks

struct BlockStack: View {
    let blocks: [Block]
    let settings: ReaderSettings
    @ScaledMetric private var scaled: CGFloat

    init(blocks: [Block], settings: ReaderSettings) {
        self.blocks = blocks
        self.settings = settings
        _scaled = ScaledMetric(wrappedValue: CGFloat(settings.fontPoints), relativeTo: .body)
    }

    var body: some View {
        let style = ReaderStyle(points: scaled, factor: CGFloat(settings.lineHeightFactor))
        VStack(alignment: .leading, spacing: scaled * 1.1) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                BlockView(block: block, style: style)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct ReaderStyle {
    let points: CGFloat
    let factor: CGFloat

    /// Extra leading so a line is `factor` times the body size.
    func lineSpacing(points size: CGFloat? = nil) -> CGFloat {
        let size = size ?? points
        let natural = Fonts.lineHeight(postScriptName: "NewsreaderRoman-Regular", size: size)
        return max(0, size * factor - natural)
    }
}

private struct BlockView: View {
    let block: Block
    let style: ReaderStyle
    @Environment(\.palette) private var p

    var body: some View {
        switch block {
        case .paragraph(let inlines):
            Text(ReaderInline.attributed(inlines, points: style.points, palette: p))
                .lineSpacing(style.lineSpacing())
                .foregroundStyle(Color(hex: p.text))
                .fixedSize(horizontal: false, vertical: true)
        case .heading(let level, let inlines):
            let size = style.points * scale(level)
            Text(ReaderInline.attributed(inlines, points: size, palette: p, bold: true))
                .lineSpacing(style.lineSpacing(points: size) * 0.6)
                .foregroundStyle(Color(hex: p.text))
                .padding(.top, style.points * 0.6)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
        case .list(let ordered, let items):
            VStack(alignment: .leading, spacing: style.points * 0.5) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text(ordered ? "\(index + 1)." : "•")
                            .font(.reader(points: style.points))
                            .foregroundStyle(Color(hex: p.muted))
                            .frame(minWidth: 22, alignment: .trailing)
                        VStack(alignment: .leading, spacing: style.points * 0.5) {
                            ForEach(Array(item.enumerated()), id: \.offset) { _, inner in
                                BlockView(block: inner, style: style)
                            }
                        }
                    }
                }
            }
        case .blockquote(let inner):
            HStack(alignment: .top, spacing: 14) {
                Rectangle().fill(Color(hex: p.outline)).frame(width: 3)
                VStack(alignment: .leading, spacing: style.points * 0.6) {
                    ForEach(Array(inner.enumerated()), id: \.offset) { _, block in
                        BlockView(block: block, style: style)
                    }
                }
                .foregroundStyle(Color(hex: p.secondary))
            }
            .fixedSize(horizontal: false, vertical: true)
        case .codeBlock(_, let text):
            ScrollView(.horizontal, showsIndicators: false) {
                Text(text)
                    .font(.system(size: style.points * 0.85, design: .monospaced))
                    .foregroundStyle(Color(hex: p.text))
                    .padding(14)
                    .textSelection(.enabled)
            }
            .background(RoundedRectangle(cornerRadius: Radius.lg).fill(Color(hex: p.inset1)))
            .overlay(RoundedRectangle(cornerRadius: Radius.lg).strokeBorder(Color(hex: p.hairline)))
        case .image(let src, let alt):
            ReaderImage(src: src, alt: alt, points: style.points)
        case .rule:
            Rectangle().fill(Color(hex: p.hairline)).frame(height: 1).padding(.vertical, 8)
        }
    }

    private func scale(_ level: Int) -> CGFloat {
        switch level {
        case 1: 1.5
        case 2: 1.32
        case 3: 1.18
        default: 1.05
        }
    }
}

private struct ReaderImage: View {
    let src: String?
    let alt: String
    let points: CGFloat
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let src, let url = URL(string: src) {
                AsyncImage(url: url) { phase in
                    switch phase {
                    case .success(let image):
                        image.resizable().scaledToFit().clipShape(RoundedRectangle(cornerRadius: Radius.lg))
                    case .failure:
                        placeholder
                    default:
                        RoundedRectangle(cornerRadius: Radius.lg).fill(Color(hex: p.inset1)).frame(height: 160)
                            .overlay { ProgressView() }
                    }
                }
                .accessibilityLabel(alt.isEmpty ? "Image" : alt)
            } else {
                placeholder
            }
            if !alt.isEmpty {
                Text(alt)
                    .font(.reader(points: points * 0.82, italic: true))
                    .foregroundStyle(Color(hex: p.muted))
            }
        }
    }

    private var placeholder: some View {
        Label(alt.isEmpty ? "Image" : "Image", systemImage: "photo")
            .font(.reader(points: points * 0.85, italic: true))
            .foregroundStyle(Color(hex: p.muted))
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: Radius.lg).fill(Color(hex: p.inset1)))
    }
}

/// Inlines to one `AttributedString`: emphasis, strong, code and links styled; links open in
/// Safari through the app's `openURL` handler.
enum ReaderInline {
    static func attributed(_ inlines: [Inline], points: CGFloat, palette p: Palette, bold: Bool = false) -> AttributedString {
        var out = AttributedString()
        append(inlines, points: points, p: p, bold: bold, italic: false, link: nil, into: &out)
        return out
    }

    private static func append(
        _ inlines: [Inline], points: CGFloat, p: Palette, bold: Bool, italic: Bool, link: URL?, into out: inout AttributedString
    ) {
        for inline in inlines {
            switch inline {
            case .text(let value):
                out.append(run(value, points, p, bold, italic, link))
            case .emphasis(let children):
                append(children, points: points, p: p, bold: bold, italic: true, link: link, into: &out)
            case .strong(let children):
                append(children, points: points, p: p, bold: true, italic: italic, link: link, into: &out)
            case .code(let value):
                var piece = run(value, points, p, bold, italic, link)
                piece.font = .system(size: points * 0.88, design: .monospaced)
                piece.backgroundColor = Color(hex: p.inset1)
                out.append(piece)
            case .link(let children, let href):
                append(children, points: points, p: p, bold: bold, italic: italic, link: URL(string: href), into: &out)
            case .image(_, let alt):
                var piece = run(alt.isEmpty ? "[image]" : "[image: \(alt)]", points, p, bold, true, nil)
                piece.foregroundColor = Color(hex: p.muted)
                out.append(piece)
            }
        }
    }

    private static func run(_ value: String, _ points: CGFloat, _ p: Palette, _ bold: Bool, _ italic: Bool, _ link: URL?) -> AttributedString {
        var piece = AttributedString(value)
        piece.font = .reader(points: points, bold: bold, italic: italic)
        if let link {
            piece.link = link
            piece.foregroundColor = Color(hex: p.text)
            piece.underlineStyle = .single
        }
        return piece
    }
}
