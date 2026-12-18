// The widget's drawing, in LestudsCommon so tests can render every family to a PNG. The widget
// target adds only the timeline and the container background.
import SwiftUI
import WidgetKit

/// What the widget draws for a family; the caller supplies the background.
public struct UpNextContent: View {
    let file: WidgetFile?
    let family: WidgetFamily
    @Environment(\.colorScheme) private var scheme

    public init(file: WidgetFile?, family: WidgetFamily) {
        self.file = file
        self.family = family
    }

    public var palette: Palette { .resolved(for: scheme) }

    public var body: some View {
        content.environment(\.palette, palette)
    }

    @ViewBuilder private var content: some View {
        switch family {
        case .accessoryInline:
            AccessoryInline(row: file?.rows.first, empty: file?.emptyMessage)
        case .accessoryRectangular:
            AccessoryRectangular(row: file?.rows.first, empty: file?.emptyMessage)
        case .accessoryCircular:
            AccessoryCircular(count: file?.rows.count ?? 0)
        case .systemSmall:
            SmallBoard(file: file)
        case .systemMedium:
            ListBoard(file: file, limit: 3)
        default:
            ListBoard(file: file, limit: 5)
        }
    }
}

// MARK: Home screen

struct SmallBoard: View {
    let file: WidgetFile?
    @Environment(\.palette) private var p

    var body: some View {
        if let row = file?.rows.first {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Circle().fill(Color(hex: p.lamp)).frame(width: 8, height: 8)
                    Text("UP NEXT").ty(Ty.column.with(size: 11), relativeTo: .caption2).foregroundStyle(Color(hex: p.muted))
                }
                Text(row.title)
                    .font(.custom("NewsreaderRoman-SemiBold", size: 18, relativeTo: .headline))
                    .foregroundStyle(Color(hex: p.text))
                    .lineLimit(4)
                    .multilineTextAlignment(.leading)
                    .minimumScaleFactor(0.85)
                Spacer(minLength: 0)
                HStack(spacing: 6) {
                    Rectangle().fill(p.laneColorOrClear(row.laneColour)).frame(width: 3, height: 14).clipShape(Capsule())
                    Text([row.lane, row.length].compactMap { $0 }.joined(separator: " · "))
                        .ty(Ty.meta.with(size: 12), relativeTo: .caption)
                        .foregroundStyle(Color(hex: p.muted))
                        .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .widgetURL(row.url)
        } else {
            EmptyBoard(message: file?.emptyMessage ?? "Open Lestuds to set up your library.")
        }
    }
}

struct ListBoard: View {
    let file: WidgetFile?
    let limit: Int
    @Environment(\.palette) private var p

    var body: some View {
        if let file, !file.rows.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 6) {
                    Circle().fill(Color(hex: p.lamp)).frame(width: 8, height: 8)
                    Text(file.sentence.uppercased())
                        .ty(Ty.column.with(size: 11), relativeTo: .caption2)
                        .foregroundStyle(Color(hex: p.muted))
                        .lineLimit(1)
                    Spacer(minLength: 0)
                    if file.inboxCount > 0 {
                        Text("\(file.inboxCount) in inbox")
                            .ty(Ty.meta.with(size: 11), relativeTo: .caption2)
                            .foregroundStyle(Color(hex: p.muted))
                    }
                }
                .padding(.bottom, 8)
                ForEach(Array(file.rows.prefix(limit).enumerated()), id: \.element.id) { index, row in
                    if index > 0 { Rectangle().fill(Color(hex: p.hairline)).frame(height: 1) }
                    Link(destination: row.url ?? URL(string: "lestuds://")!) {
                        BoardWidgetRow(row: row)
                    }
                    .frame(maxHeight: .infinity)
                }
                Spacer(minLength: 0)
            }
        } else {
            EmptyBoard(message: file?.emptyMessage ?? "Open Lestuds to set up your library.")
        }
    }
}

struct BoardWidgetRow: View {
    let row: WidgetFile.Row
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 10) {
            RoundedRectangle(cornerRadius: 1.5).fill(p.laneColorOrClear(row.laneColour)).frame(width: 3)
                .padding(.vertical, 6)
            VStack(alignment: .leading, spacing: 1) {
                Text(row.title)
                    .font(.custom("NewsreaderRoman-Medium", size: 15, relativeTo: .subheadline))
                    .foregroundStyle(Color(hex: p.text))
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                if let lane = row.lane {
                    Text(lane).ty(Ty.meta.with(size: 11), relativeTo: .caption2).foregroundStyle(Color(hex: p.muted)).lineLimit(1)
                }
            }
            Spacer(minLength: 4)
            VStack(alignment: .trailing, spacing: 3) {
                Text(row.length).ty(Ty.label.with(size: 12), relativeTo: .caption).monospacedDigit()
                    .foregroundStyle(Color(hex: p.text))
                StatusText(label: row.statusLabel)
            }
        }
        .contentShape(Rectangle())
    }
}

/// `Now` on the amber lamp, `Fits` in the signal green, `Later` muted.
struct StatusText: View {
    let label: String
    @Environment(\.palette) private var p

    var body: some View {
        let isNow = label.lowercased() == "now"
        Text(label.uppercased())
            .ty(Ty.caps.with(size: 9), relativeTo: .caption2)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .foregroundStyle(Color(hex: isNow ? p.onLamp : label.lowercased() == "fits" ? p.success : p.muted))
            .background { if isNow { Capsule().fill(Color(hex: p.lamp)) } }
    }
}

struct EmptyBoard: View {
    let message: String
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Circle().fill(Color(hex: p.lamp)).frame(width: 8, height: 8)
                Text("LESTUDS").ty(Ty.column.with(size: 11), relativeTo: .caption2).foregroundStyle(Color(hex: p.muted))
            }
            Spacer(minLength: 0)
            Text(message)
                .font(.custom("NewsreaderRoman-Medium", size: 17, relativeTo: .headline))
                .foregroundStyle(Color(hex: p.text))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

// MARK: Lock screen

struct AccessoryInline: View {
    let row: WidgetFile.Row?
    let empty: String?

    var body: some View {
        if let row { Text("\(row.title) · \(row.length)") } else { Text(empty ?? "Nothing up next") }
    }
}

struct AccessoryRectangular: View {
    let row: WidgetFile.Row?
    let empty: String?

    var body: some View {
        if let row {
            VStack(alignment: .leading, spacing: 2) {
                Text("UP NEXT · \(row.length)")
                    .font(.custom("InstrumentSans-Bold", size: 11, relativeTo: .caption2))
                    .widgetAccentable()
                Text(row.title)
                    .font(.custom("NewsreaderRoman-SemiBold", size: 15, relativeTo: .subheadline))
                    .lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .widgetURL(row.url)
        } else {
            Text(empty ?? "Nothing up next")
                .font(.custom("NewsreaderRoman-Medium", size: 14, relativeTo: .subheadline))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

struct AccessoryCircular: View {
    let count: Int

    var body: some View {
        ZStack {
            AccessoryWidgetBackground()
            VStack(spacing: 0) {
                Text("\(count)").font(.custom("InstrumentSans-Bold", size: 20, relativeTo: .title3)).widgetAccentable()
                Text("up next").font(.custom("InstrumentSans-Medium", size: 9, relativeTo: .caption2))
            }
        }
    }
}


extension Palette {
    public func laneColorOrClear(_ slot: Int?) -> Color {
        slot.map { Color(hex: lane($0)) } ?? .clear
    }
}
