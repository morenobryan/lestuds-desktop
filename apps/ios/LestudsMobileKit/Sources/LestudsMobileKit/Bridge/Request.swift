import Foundation
import LestudsCommon

/// A JSON value, so requests can be written as dictionaries and still be `Sendable`.
public enum JSONValue: Sendable, Equatable, Encodable,
    ExpressibleByStringLiteral, ExpressibleByIntegerLiteral, ExpressibleByFloatLiteral,
    ExpressibleByBooleanLiteral, ExpressibleByNilLiteral, ExpressibleByArrayLiteral,
    ExpressibleByDictionaryLiteral
{
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([JSONValue])
    case object([String: JSONValue])

    public init(stringLiteral value: String) { self = .string(value) }
    public init(integerLiteral value: Int) { self = .number(Double(value)) }
    public init(floatLiteral value: Double) { self = .number(value) }
    public init(booleanLiteral value: Bool) { self = .bool(value) }
    public init(nilLiteral: ()) { self = .null }
    public init(arrayLiteral elements: JSONValue...) { self = .array(elements) }
    public init(dictionaryLiteral elements: (String, JSONValue)...) {
        self = .object(Dictionary(elements, uniquingKeysWith: { $1 }))
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.singleValueContainer()
        switch self {
        case .null: try c.encodeNil()
        case .bool(let v): try c.encode(v)
        case .number(let v): try c.encode(v)
        case .string(let v): try c.encode(v)
        case .array(let v): try c.encode(v)
        case .object(let v): try c.encode(v)
        }
    }

    static func optional(_ value: String?) -> Self { value.map { .string($0) } ?? .null }
    static func optional(_ value: Int?) -> Self { value.map { .number(Double($0)) } ?? .null }
}

/// One call into the core: `{"type": …, fields…}`.
public struct Request: Sendable, Equatable {
    public var fields: [String: JSONValue]

    init(_ type: String, _ fields: [String: JSONValue] = [:]) {
        var all = fields
        all["type"] = .string(type)
        self.fields = all
    }

    public func json() -> String {
        let data = (try? JSONEncoder().encode(JSONValue.object(fields))) ?? Data("{}".utf8)
        return String(decoding: data, as: UTF8.self)
    }

    public var type: String {
        if case .string(let t) = fields["type"] { return t }
        return ""
    }

    /// Whether the request changes data (the widget snapshot and screens refresh after it).
    public var mutates: Bool {
        !Self.queries.contains(type)
    }

    private static let queries: Set<String> = [
        "bench", "lanes", "laneItems", "inbox", "library", "item", "search", "settings", "widgetSnapshot", "setActive",
    ]
}

extension Request {
    // MARK: Queries
    public static func bench(minutes: Int?, place: Place, lane: String?) -> Self {
        Self("bench", ["minutes": .optional(minutes), "place": .string(place.rawValue), "lane": .optional(lane)])
    }
    public static let lanes = Self("lanes")
    public static func laneItems(_ lane: String) -> Self { Self("laneItems", ["lane": .string(lane)]) }
    public static let inbox = Self("inbox")
    public static func item(_ id: String) -> Self { Self("item", ["id": .string(id)]) }
    public static func reader(_ id: String) -> Self { Self("reader", ["id": .string(id)]) }
    public static func search(_ query: String, limit: Int = 30) -> Self {
        Self("search", ["query": .string(query), "limit": .number(Double(limit))])
    }
    public static let settings = Self("settings")

    // MARK: Item commands
    public static func captureLink(_ url: String, medium: Medium = .article) -> Self {
        Self("captureLink", ["url": .string(url), "medium": .string(medium.rawValue)])
    }
    public static func addEntry(
        title: String, medium: Medium, lane: String?, minutes: Int?, url: String?, notes: String?
    ) -> Self {
        Self("addEntry", [
            "title": .string(title), "medium": .string(medium.rawValue), "lane": .optional(lane),
            "minutes": .optional(minutes), "url": .optional(url), "notes": .optional(notes),
        ])
    }
    public static func complete(_ id: String) -> Self { Self("complete", ["id": .string(id)]) }
    public static func snooze(_ id: String, preset: String) -> Self {
        Self("snooze", ["id": .string(id), "preset": .string(preset)])
    }
    public static func undo(_ token: String) -> Self { Self("undo", ["token": .string(token)]) }
    public static func triage(_ id: String, lane: String, minutes: Int?) -> Self {
        Self("triage", ["id": .string(id), "lane": .string(lane), "minutes": .optional(minutes)])
    }
    public static func triageMany(_ ids: [String], lane: String, minutes: Int?) -> Self {
        Self("triageMany", ["ids": .array(ids.map { .string($0) }), "lane": .string(lane), "minutes": .optional(minutes)])
    }
    public static func setEstimate(_ id: String, minutes: Int?) -> Self {
        Self("setEstimate", ["id": .string(id), "minutes": .optional(minutes)])
    }
    public static func setEstimate(_ id: String, text: String) -> Self {
        Self("setEstimate", ["id": .string(id), "text": .string(text)])
    }
    public static func setNotes(_ id: String, _ notes: String) -> Self {
        Self("setNotes", ["id": .string(id), "notes": .string(notes)])
    }
    public static func setPositionHint(_ id: String, _ hint: String) -> Self {
        Self("setPositionHint", ["id": .string(id), "hint": .string(hint)])
    }
    public static func setPages(_ id: String, page: Int, totalPages: Int) -> Self {
        Self("setPages", ["id": .string(id), "page": .number(Double(page)), "totalPages": .number(Double(totalPages))])
    }
    public static func setCourseProgress(_ id: String, percent: Int) -> Self {
        Self("setCourseProgress", ["id": .string(id), "percent": .number(Double(percent))])
    }
    public static func markConsumed(_ id: String) -> Self { Self("markConsumed", ["id": .string(id)]) }
    public static func setMedium(_ id: String, _ medium: Medium) -> Self {
        Self("setMedium", ["id": .string(id), "medium": .string(medium.rawValue)])
    }
    public static func moveToLane(_ id: String, lane: String) -> Self {
        Self("moveToLane", ["id": .string(id), "lane": .string(lane)])
    }
    public static func backToInbox(_ id: String) -> Self { Self("backToInbox", ["id": .string(id)]) }
    public static func moveItem(_ id: String, before: String) -> Self {
        Self("moveItem", ["id": .string(id), "before": .string(before)])
    }
    public static func moveItem(_ id: String, after: String) -> Self {
        Self("moveItem", ["id": .string(id), "after": .string(after)])
    }
    public static func delete(_ id: String) -> Self { Self("delete", ["id": .string(id)]) }
    public static func retryExtraction(_ id: String) -> Self { Self("retryExtraction", ["id": .string(id)]) }
    public static func saveProgress(_ id: String, fraction: Double) -> Self {
        Self("saveProgress", ["id": .string(id), "fraction": .number(fraction)])
    }

    // MARK: Lane commands
    public static func createLane(_ name: String) -> Self { Self("createLane", ["name": .string(name)]) }
    public static func renameLane(_ id: String, _ name: String) -> Self {
        Self("renameLane", ["id": .string(id), "name": .string(name)])
    }
    public static func setLaneColour(_ id: String, _ colour: Int?) -> Self {
        Self("setLaneColour", ["id": .string(id), "colour": .optional(colour)])
    }
    public static func setFocus(_ lane: String?) -> Self { Self("setFocus", ["lane": .optional(lane)]) }
    public static func moveLane(_ id: String, up: Bool) -> Self {
        Self("moveLane", ["id": .string(id), "direction": .string(up ? "up" : "down")])
    }
    public static func removeLane(_ id: String) -> Self { Self("removeLane", ["id": .string(id)]) }

    // MARK: Other
    public static func setReaderSettings(fontSize: String?, lineWidth: String?) -> Self {
        Self("setReaderSettings", ["fontSize": .optional(fontSize), "lineWidth": .optional(lineWidth)])
    }
    public static func setDefaultMinutes(_ minutes: Int) -> Self {
        Self("setDefaultMinutes", ["minutes": .number(Double(minutes))])
    }
    public static let ingestCaptures = Self("ingestCaptures")
    /// The app is in the foreground or not. The core starts no extraction job while it is not.
    public static func setActive(_ active: Bool) -> Self { Self("setActive", ["active": .bool(active)]) }
    public static func widgetSnapshot(minutes: Int?) -> Self {
        Self("widgetSnapshot", ["minutes": .optional(minutes)])
    }
}
