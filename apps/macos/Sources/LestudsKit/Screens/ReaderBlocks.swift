// Reader blocks to SwiftUI (R12: emphasis, strong, inline code and links are styled).
import SwiftUI

/// Sizes the sheet needs, from ViewState.
struct ReaderStyle: Hashable {
    let points: Double
    let line: Double
    let imagePrefix: String
    let imageSuffix: String

    func imageLabel(_ alt: String) -> String { imagePrefix + alt + imageSuffix }

    var body: TypeStyle { TypeStyle(family: .serif, weight: 400, size: points, line: line) }
}

enum ReaderInline {
    private struct Key: Hashable {
        let inlines: [InlineState]
        let style: ReaderStyle
        let accent: UInt32
        let bold: Bool
    }

    @MainActor private static var memo: [Key: AttributedString] = [:]
    private static let memoLimit = 512

    /// Memoised `attributed`: a block re-rendered with the same content, style and link colour
    /// reuses its string. Main thread only (it is called from view bodies).
    @MainActor
    static func cachedAttributed(
        _ inlines: [InlineState], style: ReaderStyle, palette p: Palette, bold: Bool = false
    ) -> AttributedString {
        let key = Key(inlines: inlines, style: style, accent: p.accent, bold: bold)
        if let hit = memo[key] { return hit }
        let built = attributed(inlines, style: style, palette: p, bold: bold)
        if memo.count >= memoLimit { memo.removeAll(keepingCapacity: true) }
        memo[key] = built
        return built
    }

    /// `bold` is the block's own weight (headings); each run sets its font, so it must start there.
    static func attributed(
        _ inlines: [InlineState], style: ReaderStyle, palette p: Palette, bold: Bool = false
    ) -> AttributedString {
        var out = AttributedString()
        append(inlines, style: style, palette: p, bold: bold, italic: false, link: nil, into: &out)
        return out
    }

    private static func font(_ style: ReaderStyle, bold: Bool, italic: Bool) -> Font {
        let face = style.body.with(weight: bold ? 600 : 400, italic: italic)
        return .custom(face.postScriptName, fixedSize: face.size)
    }

    private static func append(
        _ inlines: [InlineState], style: ReaderStyle, palette p: Palette,
        bold: Bool, italic: Bool, link: URL?, into out: inout AttributedString
    ) {
        for inline in inlines {
            switch inline {
            case .text(let value):
                out.append(run(value, style, p, bold, italic, link))
            case .emphasis(let children):
                append(children, style: style, palette: p, bold: bold, italic: true, link: link, into: &out)
            case .strong(let children):
                append(children, style: style, palette: p, bold: true, italic: italic, link: link, into: &out)
            case .code(let value):
                var piece = run(value, style, p, bold, italic, link)
                piece.font = .system(size: style.points * 0.88, design: .monospaced)
                piece.backgroundColor = Color(hex: p.inset1)
                out.append(piece)
            case .link(let children, let href):
                append(
                    children, style: style, palette: p, bold: bold, italic: italic,
                    link: URL(string: href), into: &out)
            case .image(_, let alt):
                var piece = run(style.imageLabel(alt), style, p, bold, true, nil)
                piece.foregroundColor = Color(hex: p.muted)
                out.append(piece)
            }
        }
    }

    private static func run(
        _ value: String, _ style: ReaderStyle, _ p: Palette, _ bold: Bool, _ italic: Bool, _ link: URL?
    ) -> AttributedString {
        var piece = AttributedString(value)
        piece.font = font(style, bold: bold, italic: italic)
        if let link {
            piece.link = link
            piece.foregroundColor = Color(hex: p.accent)
            piece.underlineStyle = .single
        }
        return piece
    }
}

enum ListMarker {
    static func prefix(ordered: Bool, index: Int) -> String { ordered ? "\(index + 1). " : "• " }
}

/// A stack of blocks at the sheet's text size.
struct BlockStack: View {
    let blocks: [BlockState]
    let style: ReaderStyle
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                BlockView(block: block, style: style).equatable()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The article's top-level blocks, built lazily so opening, closing and scrolling cost what is
/// on screen, not the article's length. Ids are block indices (stable for a document). Each
/// block reports, only while it straddles the viewport's top edge, how far past that edge it
/// has scrolled; the reader turns that into progress without touching this view's body.
struct LazyBlockColumn: View, Equatable {
    let blocks: [BlockState]
    let style: ReaderStyle
    let onTop: @MainActor (Int, Double) -> Void

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.blocks == rhs.blocks && lhs.style == rhs.style
    }

    var body: some View {
        LazyVStack(alignment: .leading, spacing: 20) {
            ForEach(blocks.indices, id: \.self) { index in
                BlockView(block: blocks[index], style: style).equatable()
                    .id(index)
                    .onGeometryChange(for: Double?.self) { proxy in
                        let frame = proxy.frame(in: .scrollView)
                        guard frame.minY <= 0, frame.maxY > 0 else { return nil }
                        return frame.height > 0 ? Double(-frame.minY / frame.height) : 0
                    } action: { within in
                        if let within { onTop(index, within) }
                    }
            }
        }
        // Not a scrollTargetLayout: SwiftUI would then settle on the first block when the article
        // opens, scrolling the title above it out of view. Restores find blocks by id without it.
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct BlockView: View, Equatable {
    let block: BlockState
    let style: ReaderStyle
    @Environment(\.palette) private var p

    /// Environment changes (the palette) still re-render; only equal block + style skip the body.
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.block == rhs.block && lhs.style == rhs.style
    }

    var body: some View {
        switch block {
        case .paragraph(let inlines):
            Text(ReaderInline.cachedAttributed(inlines, style: style, palette: p))
                .ty(style.body)
                .frame(maxWidth: .infinity, alignment: .leading)
        case .heading(let level, let children):
            let size: CGFloat = level <= 1 ? 20 : 18
            let heading = ReaderStyle(
                points: size, line: style.line, imagePrefix: style.imagePrefix, imageSuffix: style.imageSuffix)
            Text(ReaderInline.cachedAttributed(children, style: heading, palette: p, bold: true))
                .ty(heading.body.with(weight: 600))
                .frame(maxWidth: .infinity, alignment: .leading)
        case .list(let ordered, let items):
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(items.enumerated()), id: \.offset) { index, item in
                    HStack(alignment: .firstTextBaseline, spacing: 0) {
                        Text(ListMarker.prefix(ordered: ordered, index: index)).ty(style.body)
                        BlockStack(blocks: item, style: style)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        case .blockquote(let inner):
            BlockStack(blocks: inner, style: style)
                .foregroundStyle(Color(hex: p.muted))
                .padding(.leading, 12)
        case .codeBlock(let language, let text):
            VStack(alignment: .leading, spacing: 0) {
                if let language, !language.isEmpty {
                    Text(language).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                }
                Text(text).font(.system(size: 14, design: .monospaced))
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
        case .image(let src, let alt, let width, let height):
            ReaderPicture(
                url: src.flatMap(ReaderImages.address), alt: alt,
                declared: ReaderPicture.declaredSize(width: width, height: height), style: style)
        case .table(let rows):
            ReaderTable(rows: rows, style: style)
        case .rule:
            Rectangle().fill(Color(hex: p.inset1)).frame(height: 4).frame(maxWidth: .infinity)
        }
    }
}
