import LestudsCommon
import SwiftUI
import WidgetKit

struct UpNextEntry: TimelineEntry {
    let date: Date
}

struct UpNextProvider: TimelineProvider {
    func placeholder(in context: Context) -> UpNextEntry { UpNextEntry(date: .now) }
    func getSnapshot(in context: Context, completion: @escaping (UpNextEntry) -> Void) {
        completion(UpNextEntry(date: .now))
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<UpNextEntry>) -> Void) {
        completion(Timeline(entries: [UpNextEntry(date: .now)], policy: .never))
    }
}

struct UpNextWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "UpNext", provider: UpNextProvider()) { _ in
            Text("Up next")
                .containerBackground(.background, for: .widget)
        }
        .configurationDisplayName("Up next")
        .description("What to read in the time you have.")
    }
}

@main
struct LestudsWidgetBundle: WidgetBundle {
    var body: some Widget { UpNextWidget() }
}
