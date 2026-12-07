// The Reader: the board's top bar, a progress rule, the article straight on the ground with
// ruled side columns, scroll reporting and restore. Every word comes from `ReaderState`.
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
            VStack(spacing: 0) {
                BoardRule()
                Text(emptyMessage ?? "")
                    .ty(Ty.body)
                    .foregroundStyle(Color(hex: p.muted))
                    .padding(.horizontal, 16).padding(.vertical, 24)
                    .frame(maxWidth: .infinity, alignment: .leading)
                BoardRule()
            }
            .padding(.horizontal, 48).padding(.top, 28)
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
            let tier = BoardTier.forWidth(geometry.size.width)
            VStack(spacing: 0) {
                controls(tier: tier)
                // The progress line is the bar's bottom rule.
                BoardProgress(fraction: reader.progress)
                    .accessibilityIdentifier("reader-progress")
                if let line = reader.delete.confirmLine {
                    DeleteConfirmLine(text: line).padding(.horizontal, tier.inset - 16).padding(.top, 6)
                }
                scrollBody(sideColumns: sideColumns, tier: tier)
                // The keys stay in view at every width: the side column when it shows, else here.
                if !sideColumns {
                    HintLine(
                        keys: reader.hints,
                        more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") { store.send(.toggleShortcuts) },
                        pinned: true, inset: tier.inset)
                        .background(Color(hex: p.ground))
                }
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

    /// The bar: back, the two segment tracks with their key captions, then the action chips.
    /// Below the widest tier the chips shrink to their keys; below that the bar wraps.
    private func controls(tier: BoardTier) -> some View {
        ViewThatFits(in: .horizontal) {
            bar(keyOnly: tier.keyOnlyActions)
            bar(keyOnly: true)
            Wrap(spacing: 16, lineSpacing: 10) {
                back
                settings
                actions(keyOnly: true)
            }
        }
        .padding(.horizontal, tier.inset - 10)
        .padding(.leading, 10)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(hex: p.ground))
    }

    private func bar(keyOnly: Bool) -> some View {
        HStack(alignment: .bottom, spacing: 16) {
            back
            Spacer(minLength: 12)
            settings
            Spacer(minLength: 12)
            actions(keyOnly: keyOnly)
        }
    }

    private var back: some View {
        TextButton(label: reader.backLabel, tone: .muted, id: "close-reader") { store.send(.closeReader) }
            .padding(.leading, -10)
    }

    private func actions(keyOnly: Bool) -> some View {
        HStack(spacing: 6) {
            ActionChip(hint: reader.doneHint, label: reader.doneLabel, keyOnly: keyOnly, id: "reader-done") {
                store.send(.completeOpen)
            }
            // Armed, the delete chip always shows its words.
            ActionChip(
                hint: reader.deleteHint, label: reader.delete.label, keyOnly: keyOnly && !reader.delete.armed,
                ink: reader.delete.armed ? p.danger : nil, id: "reader-delete"
            ) { store.send(.deleteItem(reader.id)) }
        }
    }

    private var settings: some View {
        HStack(alignment: .bottom, spacing: 20) {
            BoardControl(hint: reader.textHint, size: .small) {
                ForEach(reader.fontOptions, id: \.value) { option in
                    Segment(label: option.label, active: option.active, size: .small, id: "reader-font-\(option.value)", help: option.help) {
                        if let size = ReaderFontSize(rawValue: option.value) { store.send(.setReaderFont(size)) }
                    }
                }
            }
            BoardControl(hint: reader.widthHint, size: .small) {
                ForEach(reader.widthOptions, id: \.value) { option in
                    Segment(label: option.label, active: option.active, size: .small, id: "reader-width-\(option.value)", help: option.help) {
                        if let width = ReaderLineWidth(rawValue: option.value) { store.send(.setReaderWidth(width)) }
                    }
                }
            }
        }
        .fixedSize()
    }

    // MARK: Sheet

    private func scrollBody(sideColumns: Bool, tier: BoardTier) -> some View {
        let style = ReaderStyle(
            points: reader.fontPoints, line: reader.lineHeight,
            imagePrefix: reader.imagePrefix, imageSuffix: reader.imageSuffix)
        let articleScroll = ScrollView(.vertical) {
            article(style: style)
                .frame(maxWidth: .infinity)
                .padding(.horizontal, sideColumns ? 0 : tier.inset)
                .padding(.top, 32).padding(.bottom, 56)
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
        // Only the article scrolls; the side columns stay put so the keys stay in view.
        return HStack(alignment: .top, spacing: 40) {
            if sideColumns { details.frame(width: 184, alignment: .topLeading).padding(.top, 32) }
            articleScroll
            if sideColumns { keys.frame(width: 184, alignment: .topLeading).padding(.top, 32) }
        }
        .padding(.horizontal, sideColumns ? tier.inset : 0)
    }

    /// The article straight on the ground: a muted meta line, the title, the text.
    private func article(style: ReaderStyle) -> some View {
        VStack(alignment: .leading, spacing: 20) {
            VStack(alignment: .leading, spacing: 12) {
                Text(reader.metaLine).ty(Ty.meta.with(weight: 500))
                    .foregroundStyle(Color(hex: p.muted))
                Text(reader.title.noHyphenBreak)
                    .ty(Ty.heading.with(size: 46, line: 50, weight: 600))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            VStack(alignment: .leading, spacing: 20) {
                if reader.blocks.isEmpty, let message = reader.emptyMessage {
                    VStack(spacing: 0) {
                        BoardRule()
                        Text(message).ty(Ty.body)
                            .foregroundStyle(Color(hex: p.muted))
                            .padding(.vertical, 20)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        BoardRule()
                    }
                } else {
                    BlockStack(blocks: reader.blocks, style: style)
                }
                if let end = reader.endLine { endOfArticle(end) }
            }
        }
        .tint(Color(hex: p.accent))
        .foregroundStyle(Color(hex: p.text))
        .frame(maxWidth: reader.columnWidth, alignment: .leading)
    }

    /// The end of the article: a ruled sans line and the same mark done chip as the bar.
    private func endOfArticle(_ line: String) -> some View {
        VStack(spacing: 0) {
            BoardRule()
            HStack(spacing: 12) {
                Text(line).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                Spacer(minLength: 0)
                ActionChip(hint: reader.doneHint, label: reader.doneLabel, keyOnly: false, id: "reader-end-done") {
                    store.send(.completeOpen)
                }
            }
            .padding(.vertical, 12)
            BoardRule()
        }
        .padding(.top, 24)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("reader-end")
    }

    /// On the Bench: the item's kind and length, then a thin progress line and its percentage.
    private var details: some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardSectionHead(label: reader.sideCaps)
            Text(reader.sideMeta).ty(Ty.body.with(size: 14, line: 20))
                .foregroundStyle(Color(hex: p.muted))
            if let lane = reader.lane {
                HStack(spacing: 6) {
                    LaneSwatch(index: reader.laneColour)
                    Text(lane).ty(Ty.body.with(size: 14, line: 20)).lineLimit(1)
                        .foregroundStyle(Color(hex: p.muted))
                }
                .padding(.top, 2)
            }
            BoardProgress(fraction: reader.progress).padding(.top, 12)
            Text(reader.progressLabel).ty(Ty.meta.with(weight: 400)).monospacedDigit()
                .foregroundStyle(Color(hex: p.muted))
                .padding(.top, 6)
        }
    }

    /// Keys: the same hints as the pinned footer, the key bold and the action regular.
    private var keys: some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardSectionHead(label: reader.keysCaps)
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(reader.hints.enumerated()), id: \.offset) { _, hint in
                    HintText(
                        hint: hint, style: Ty.meta.with(size: 13, line: 18, weight: 400),
                        keyColour: Color(hex: p.text))
                }
            }
            .foregroundStyle(Color(hex: p.muted))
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
