// The Up next widget. It reads only `widget.json` from the App Group container (the app writes
// it after every change); it never opens the database. Every row is a Link to its deep link.
import LestudsCommon
import SwiftUI
import WidgetKit

struct UpNextEntry: TimelineEntry {
    let date: Date
    let file: WidgetFile?
}

struct UpNextProvider: TimelineProvider {
    func placeholder(in context: Context) -> UpNextEntry { UpNextEntry(date: .now, file: .placeholder) }

    func getSnapshot(in context: Context, completion: @escaping (UpNextEntry) -> Void) {
        completion(UpNextEntry(date: .now, file: context.isPreview ? .placeholder : WidgetFile.loadFromAppGroup()))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<UpNextEntry>) -> Void) {
        // The app asks for a reload after every change; the hourly refresh is only a backstop.
        let entry = UpNextEntry(date: .now, file: WidgetFile.loadFromAppGroup())
        completion(Timeline(entries: [entry], policy: .after(.now.addingTimeInterval(3600))))
    }
}

struct UpNextView: View {
    let entry: UpNextEntry
    @Environment(\.widgetFamily) private var family
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        UpNextContent(file: entry.file, family: family)
            .containerBackground(for: .widget) { Color(hex: Palette.resolved(for: scheme).ground) }
    }
}

struct UpNextWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "UpNext", provider: UpNextProvider()) { entry in
            UpNextView(entry: entry)
        }
        .configurationDisplayName("Up next")
        .description("What to read next in the time you have.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge, .accessoryRectangular, .accessoryInline, .accessoryCircular])
    }
}

@main
struct LestudsWidgetBundle: WidgetBundle {
    init() { Fonts.register() }

    var body: some Widget { UpNextWidget() }
}
