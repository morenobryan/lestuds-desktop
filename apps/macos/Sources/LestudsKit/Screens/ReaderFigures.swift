// The reader's pictures and tables.
import SwiftUI

/// One picture, no wider than the column or its own size. Its space is reserved from the
/// declared size while it loads; without a source, or when loading fails, its description
/// stands in. Clicking opens the full picture in the browser.
struct ReaderPicture: View {
    let url: URL?
    let alt: String
    let declared: CGSize?
    let style: ReaderStyle
    @State private var image: NSImage?
    @State private var failed = false
    @Environment(\.palette) private var p
    @Environment(\.openURL) private var openURL

    init(url: URL?, alt: String, declared: CGSize?, style: ReaderStyle) {
        self.url = url
        self.alt = alt
        self.declared = declared
        self.style = style
        _image = State(initialValue: url.flatMap { ReaderImages.shared.cached($0) })
    }

    static func declaredSize(width: Int?, height: Int?) -> CGSize? {
        guard let width, let height, width > 0, height > 0 else { return nil }
        return CGSize(width: width, height: height)
    }

    var body: some View {
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .task(id: url) {
                guard let url, image == nil else { return }
                let loaded = await ReaderImages.shared.load(url)
                guard !Task.isCancelled else { return }
                image = loaded
                failed = loaded == nil
            }
    }

    @ViewBuilder private var content: some View {
        if let image, let url {
            Button { openURL(url) } label: {
                Image(nsImage: image)
                    .resizable()
                    .aspectRatio(image.size, contentMode: .fit)
                    .frame(maxWidth: declared?.width ?? image.size.width)
                    .clipShape(RoundedRectangle(cornerRadius: Radius.md))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(Text(verbatim: style.imageLabel(alt)))
        } else if let declared, url != nil, !failed {
            RoundedRectangle(cornerRadius: Radius.md)
                .fill(Color(hex: p.inset1))
                .aspectRatio(declared, contentMode: .fit)
                .frame(maxWidth: declared.width)
                .accessibilityLabel(Text(verbatim: style.imageLabel(alt)))
        } else {
            Text(style.imageLabel(alt)).ty(style.body.with(italic: true))
                .foregroundStyle(Color(hex: p.muted))
        }
    }
}

/// A data table: equal columns that wrap their text, ruled between rows. Past five columns
/// the cells would be slivers, so the table keeps readable columns and scrolls sideways.
struct ReaderTable: View {
    let rows: [TableRowState]
    let style: ReaderStyle
    @Environment(\.palette) private var p

    static let fittingColumns = 5
    static let scrollingColumnWidth: CGFloat = 150

    private var columns: Int { rows.map(\.cells.count).max() ?? 0 }

    var body: some View {
        if columns > Self.fittingColumns {
            ScrollView(.horizontal) {
                grid.frame(width: CGFloat(columns) * Self.scrollingColumnWidth)
            }
        } else {
            grid
        }
    }

    private var grid: some View {
        let cell = ReaderStyle(
            points: style.points * 0.88, line: style.line * 0.88,
            imagePrefix: style.imagePrefix, imageSuffix: style.imageSuffix)
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(alignment: .top, spacing: 16) {
                    ForEach(0..<columns, id: \.self) { column in
                        let content = column < row.cells.count ? row.cells[column] : []
                        Text(ReaderInline.cachedAttributed(content, style: cell, palette: p, bold: row.header))
                            .ty(cell.body)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(.vertical, 8)
                Rectangle().fill(Color(hex: p.inset1)).frame(height: row.header ? 2 : 1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
