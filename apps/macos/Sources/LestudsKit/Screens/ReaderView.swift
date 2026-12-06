// The Reader: control row, progress bar, the sheet with optional side columns, scroll
// reporting and restore. Mirrors crates/lestuds-desktop/src/reader.rs.
import SwiftUI

struct ReaderView: View {
    let store: AppStore
    let reader: ReaderState?
    let emptyMessage: String?
    @Environment(\.palette) private var p

    var body: some View {
        if let reader {
            ReaderContent(store: store, reader: reader)
                // A new article starts with fresh scroll state, not the previous one's range.
                .id(reader.id)
        } else {
            Text(emptyMessage ?? "")
                .ty(Ty.body)
                .foregroundStyle(Color(hex: p.text))
                .padding(24)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
    }
}

private struct ReaderContent: View {
    let store: AppStore
    let reader: ReaderState
    @Environment(\.palette) private var p
    @State private var scroll = ReaderScroll()
    @State private var position = ScrollPosition(edge: .top)
    @State private var throttle: FrameThrottle?

    var body: some View {
        GeometryReader { geometry in
            let sideColumns = geometry.size.width >= Layout.readerSideColumnsMin
            VStack(spacing: 0) {
                controls
                if let line = reader.delete.confirmLine { DeleteConfirmLine(text: line) }
                Bar(width: nil, height: 3, fraction: reader.progress, track: p.inset0)
                    .accessibilityIdentifier("reader-progress")
                scrollBody(sideColumns: sideColumns)
            }
        }
        .accessibilityIdentifier("screen-reader")
        .onAppear {
            if throttle == nil {
                throttle = FrameThrottle { store.send(.readerScrolled($0)) }
            }
            apply(scroll.receiveAndUpdate(reader.restore))
            apply(scroll.setBodyLoaded(reader.endLine != nil))
        }
        .onDisappear { throttle?.flushNow() }
        .onChange(of: reader.restore) { _, restore in
            apply(scroll.receiveAndUpdate(restore))
        }
        .onChange(of: reader.endLine != nil) { _, loaded in
            apply(scroll.setBodyLoaded(loaded))
        }
        .onChange(of: store.readerScroll) { _, request in
            guard let request else { return }
            let target = request.step.target(from: scroll.metrics)
            if NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
                position.scrollTo(y: target)
            } else {
                withAnimation(.easeOut(duration: 0.16)) { position.scrollTo(y: target) }
            }
        }
    }

    // MARK: Controls

    private var controls: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                back
                Spacer(minLength: 12)
                settings
                Spacer(minLength: 12)
                done
            }
            Wrap(spacing: 12, lineSpacing: 8) {
                back
                settings
                done
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(hex: p.ground))
    }

    private var back: some View {
        TextButton(label: reader.backLabel, tone: .muted, id: "close-reader") { store.send(.closeReader) }
    }

    private var done: some View {
        HStack(spacing: 2) {
            TextButton(label: reader.doneLabel, tone: .text, key: "x", id: "reader-done") { store.send(.completeOpen) }
            DeleteButton(control: reader.delete, id: "reader-delete") { store.send(.deleteItem(reader.id)) }
        }
    }

    private var settings: some View {
        HStack(spacing: 12) {
            Caps(label: reader.textCaps, colour: Color(hex: p.muted))
            SegTrack(size: .small) {
                ForEach(reader.fontOptions, id: \.value) { option in
                    Segment(label: option.label, active: option.active, size: .small, id: "reader-font-\(option.value)", help: option.help) {
                        if let size = ReaderFontSize(rawValue: option.value) { store.send(.setReaderFont(size)) }
                    }
                }
            }
            Caps(label: reader.widthCaps, colour: Color(hex: p.muted))
            SegTrack(size: .small) {
                ForEach(reader.widthOptions, id: \.value) { option in
                    Segment(label: option.label, active: option.active, size: .small, id: "reader-width-\(option.value)", help: option.help) {
                        if let width = ReaderLineWidth(rawValue: option.value) { store.send(.setReaderWidth(width)) }
                    }
                }
            }
        }
    }

    // MARK: Sheet

    private func scrollBody(sideColumns: Bool) -> some View {
        let style = ReaderStyle(
            points: reader.fontPoints, line: reader.lineHeight,
            imagePrefix: reader.imagePrefix, imageSuffix: reader.imageSuffix)
        return ScrollView(.vertical) {
            HStack(alignment: .top, spacing: 32) {
                if sideColumns { details.frame(width: 184, alignment: .topLeading) }
                sheet(style: style, sideColumns: sideColumns)
                if sideColumns { keys.frame(width: 184, alignment: .topLeading) }
            }
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 40)
            .padding(.vertical, 24)
            .textSelection(.enabled)
            .environment(\.openURL, OpenURLAction { url in
                // R11: every link goes to Rust, which gates what may open.
                store.send(.openLink(url.absoluteString))
                return .handled
            })
        }
        .scrollPosition($position)
        .onScrollGeometryChange(for: ScrollMetrics.self) { geometry in
            ScrollMetrics(
                offset: geometry.contentOffset.y + geometry.contentInsets.top,
                content: geometry.contentSize.height,
                container: geometry.containerSize.height - geometry.contentInsets.top
                    - geometry.contentInsets.bottom)
        } action: { _, metrics in
            apply(scroll.update(metrics))
        }
        .onScrollPhaseChange { _, phase in
            if phase == .idle { throttle?.flushNow() }
        }
    }

    private func sheet(style: ReaderStyle, sideColumns: Bool) -> some View {
        VStack(alignment: .leading, spacing: 20) {
            Caps(label: reader.metaCaps, colour: Color(hex: p.article))
            Text(reader.title.noHyphenBreak)
                .ty(Ty.heading.with(size: 46, line: 50, weight: 600))
                .frame(maxWidth: .infinity, alignment: .leading)
            VStack(alignment: .leading, spacing: 20) {
                if reader.blocks.isEmpty, let message = reader.emptyMessage {
                    Text(message).ty(Ty.body)
                        .foregroundStyle(Color(hex: p.muted))
                        .padding(24)
                } else {
                    BlockStack(blocks: reader.blocks, style: style)
                }
                if let end = reader.endLine { endOfArticle(end) }
            }
            .frame(maxWidth: reader.columnWidth, alignment: .leading)
        }
        .tint(Color(hex: p.accent))
        .foregroundStyle(Color(hex: p.text))
        .padding(.horizontal, sideColumns ? 68 : 24)
        .padding(.vertical, 48)
        .frame(maxWidth: reader.columnWidth + 136, alignment: .leading)
        .background(HeroBackground())
    }

    /// The end of the article: a quiet line and the same Mark done as the header.
    private func endOfArticle(_ line: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Rectangle().fill(Color(hex: p.hairline)).frame(height: 1)
            HStack(spacing: 12) {
                Text(line).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                Spacer(minLength: 0)
                TextButton(label: reader.doneLabel, tone: .text, key: "x", id: "reader-end-done") {
                    store.send(.completeOpen)
                }
            }
        }
        .padding(.top, 24)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("reader-end")
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 12) {
            Caps(label: reader.sideCaps, colour: Color(hex: p.muted))
            Text(reader.sideMeta).ty(Ty.body.with(size: 14, line: 20))
                .foregroundStyle(Color(hex: p.muted))
        }
    }

    private var keys: some View {
        VStack(alignment: .leading, spacing: 12) {
            Caps(label: reader.keysCaps, colour: Color(hex: p.muted))
            ForEach(reader.keyLines, id: \.self) { line in
                Text(line).ty(Ty.body.with(size: 14, line: 20))
                    .foregroundStyle(Color(hex: p.muted))
            }
        }
    }

    // MARK: Scroll actions

    private func apply(_ action: ReaderScroll.Action?) {
        switch action {
        case .scrollTo(let y): position.scrollTo(y: y)
        case .report(let fraction): throttle?.submit(fraction)
        case nil: break
        }
    }
}

extension ReaderScroll {
    /// Take a restore and apply it against geometry that may already be known.
    mutating func receiveAndUpdate(_ restore: RestoreState?) -> Action? {
        receive(restore)
        guard isRestorePending, metrics.scrollable else { return nil }
        return update(metrics)
    }
}
