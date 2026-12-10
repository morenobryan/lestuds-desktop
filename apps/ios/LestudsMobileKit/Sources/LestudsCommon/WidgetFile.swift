import Foundation

/// The contents of `widget.json`, which the app writes after every change and the widget reads.
/// It is the widget's only data source; the widget never opens the database.
public struct WidgetFile: Codable, Equatable, Sendable {
    public struct Row: Codable, Equatable, Sendable, Identifiable {
        public var id: String
        public var title: String
        public var kind: String
        public var medium: Medium
        public var lane: String?
        public var laneColour: Int?
        public var length: String
        public var estMinutes: Int?
        public var progressLabel: String?
        public var statusLabel: String
        public var deepLink: String

        public init(
            id: String, title: String, kind: String, medium: Medium, lane: String? = nil,
            laneColour: Int? = nil, length: String, estMinutes: Int? = nil, progressLabel: String? = nil,
            statusLabel: String, deepLink: String
        ) {
            self.id = id
            self.title = title
            self.kind = kind
            self.medium = medium
            self.lane = lane
            self.laneColour = laneColour
            self.length = length
            self.estMinutes = estMinutes
            self.progressLabel = progressLabel
            self.statusLabel = statusLabel
            self.deepLink = deepLink
        }

        public var url: URL? { URL(string: deepLink) }
    }

    public var version: Int
    public var updatedAt: String
    public var place: String
    public var minutes: Int
    public var sentence: String
    public var rows: [Row]
    public var inboxCount: Int
    public var emptyMessage: String

    public init(
        version: Int = 1, updatedAt: String = "", place: String = "phone", minutes: Int = 15,
        sentence: String, rows: [Row], inboxCount: Int = 0, emptyMessage: String
    ) {
        self.version = version
        self.updatedAt = updatedAt
        self.place = place
        self.minutes = minutes
        self.sentence = sentence
        self.rows = rows
        self.inboxCount = inboxCount
        self.emptyMessage = emptyMessage
    }

    public static func fileURL(in home: URL) -> URL {
        home.appending(path: "widget.json")
    }

    /// Decode the file's bytes. Unknown fields are ignored.
    public static func decode(_ data: Data) throws -> Self {
        try JSONDecoder().decode(Self.self, from: data)
    }

    /// The snapshot in the App Group container: `setupNeeded` in a build without one, nil when
    /// the app has not written a snapshot yet or it is unreadable.
    public static func loadFromAppGroup() -> Self? {
        guard let root = AppGroup.root else { return .setupNeeded }
        return load(from: root)
    }

    /// The snapshot in `home`, or nil when the app has not written one yet or it is unreadable.
    public static func load(from home: URL) -> Self? {
        guard let data = try? Data(contentsOf: fileURL(in: home)) else { return nil }
        return try? decode(data)
    }

    /// What the widget shows in a build that has no App Group container.
    public static let setupNeeded = Self(
        sentence: "", rows: [], emptyMessage: "Lestuds isn't set up in this build. Open the app.")

    /// What the widget shows before the app has written anything.
    public static let placeholder = Self(
        sentence: "15 minutes on the phone",
        rows: [
            Row(
                id: "1", title: "The thing worth reading next", kind: "Article", medium: .article,
                lane: "Reading", laneColour: 0, length: "12 min", estMinutes: 12,
                statusLabel: "Now", deepLink: "lestuds://item/1"),
            Row(
                id: "2", title: "A paper for the train", kind: "Paper", medium: .paper,
                lane: "Research", laneColour: 1, length: "20 min", estMinutes: 20,
                statusLabel: "Fits", deepLink: "lestuds://item/2"),
        ],
        inboxCount: 3, emptyMessage: "Nothing fits right now.")
}
