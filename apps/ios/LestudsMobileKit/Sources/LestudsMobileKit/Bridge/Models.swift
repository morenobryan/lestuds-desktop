// Codable models for every response of the mobile core (docs/superpowers/specs/
// 2026-12-09-lestuds-m10-mobile-contract.md). Unknown fields are ignored; absent and null are
// the same. Every label an app shows is worded in Rust, so these only carry text.
import Foundation
import LestudsCommon

public enum Place: String, Codable, CaseIterable, Sendable, Hashable {
    case desk, phone, bed
}

public enum ItemState: String, Codable, Sendable, Hashable {
    case inbox, queued, reading, done, archived
}

public enum ExtractionStatus: String, Codable, Sendable, Hashable {
    case pending, ok, failed, manual
}

public enum BoardStatus: String, Codable, Sendable, Hashable {
    case now, fits, later
}

public struct Extraction: Codable, Sendable, Hashable {
    public var status: ExtractionStatus
    public var retrying: Bool
}

public struct LaneCounts: Codable, Sendable, Hashable {
    public var live: Int
    public var queued: Int
    public var reading: Int
    public var done: Int
}

public struct LaneInfo: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var name: String
    public var colour: Int?
    public var colourSlot: Int
    public var isFocus: Bool
    public var position: Int
    public var counts: LaneCounts
    public var countLabel: String
}

public struct ItemRow: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var title: String
    public var medium: Medium
    public var kind: String
    public var state: ItemState
    public var stateLabel: String
    public var lane: String?
    public var laneId: String?
    public var laneColour: Int?
    public var estMinutes: Int?
    public var length: String
    public var progress: Double
    public var progressLabel: String?
    public var positionHint: String?
    public var snoozedUntil: String?
    public var extraction: Extraction
    public var extractionLine: String?
    public var hasLink: Bool
    public var canRead: Bool
    public var url: String?
    public var urlLine: String
    public var siteLine: String?
}

public struct BenchRow: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var title: String
    public var medium: Medium
    public var kind: String
    public var state: ItemState
    public var stateLabel: String
    public var lane: String?
    public var laneId: String?
    public var laneColour: Int?
    public var inFocus: Bool
    public var estMinutes: Int?
    public var length: String
    public var progress: Double
    public var progressLabel: String?
    public var positionHint: String?
    public var extraction: Extraction
    public var extractionWord: String?
    public var hasLink: Bool
    public var url: String?
    public var status: BoardStatus
    public var statusLabel: String
    public var fit: String?
    public var sub: String?
    public var boarding: Bool
    public var almostDone: Bool
    public var canRead: Bool
}

public struct Moment: Codable, Sendable, Hashable {
    public var minutes: Int?
    public var place: Place
    public var lane: String?
}

public struct LaneChip: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var name: String
    public var colourSlot: Int
    public var isFocus: Bool
    public var count: Int
    public var chosen: Bool
}

public struct MinutesOption: Codable, Sendable, Hashable {
    public var label: String
    public var minutes: Int?
    public var active: Bool
}

public struct PlaceOption: Codable, Sendable, Hashable {
    public var label: String
    public var place: Place
    public var active: Bool
}

public struct BenchCounts: Codable, Sendable, Hashable {
    public var excludedByPlace: Int
    public var snoozed: Int
}

public struct FooterAction: Codable, Sendable, Hashable {
    public var label: String
    public var place: Place
}

public struct BenchData: Codable, Sendable, Hashable {
    public var moment: Moment
    public var sentence: String
    public var sentenceLead: String
    public var sentencePlace: String
    public var rows: [BenchRow]
    public var later: [BenchRow]
    public var laterLabel: String
    public var lanes: [LaneChip]
    public var minutesOptions: [MinutesOption]
    public var placeOptions: [PlaceOption]
    public var counts: BenchCounts
    public var footer: String
    public var footerAction: FooterAction?
    public var emptyMessage: String?
    public var inboxCount: Int
}

public struct LanesData: Codable, Sendable, Hashable {
    public var lanes: [LaneInfo]
    public var inboxCount: Int
}

public struct LaneItemsData: Codable, Sendable, Hashable {
    public var lane: LaneInfo
    public var items: [ItemRow]
}

public struct EstimatePreset: Codable, Sendable, Hashable, Identifiable {
    public var minutes: Int
    public var label: String
    public var id: Int { minutes }
}

public struct InboxData: Codable, Sendable, Hashable {
    public var items: [ItemRow]
    public var count: Int
    public var countLine: String?
    public var lanes: [LaneInfo]
    public var estimatePresets: [EstimatePreset]
    public var emptyMessage: String?
}

public struct LibraryData: Codable, Sendable, Hashable {
    public var items: [ItemRow]
    public var countLine: String?
    public var emptyMessage: String?
}

public struct MetadataLine: Codable, Sendable, Hashable {
    public var label: String
    public var value: String
    public var colour: Int?
}

public struct DetailActions: Codable, Sendable, Hashable {
    public var openReader: Bool
    public var openOriginal: Bool
    public var complete: Bool
    public var snooze: Bool
    public var triage: Bool
    public var backToInbox: Bool
    public var moveToLane: Bool
    public var editNotes: Bool
    public var editPosition: Bool
    public var editPages: Bool
    public var editCourseProgress: Bool
    public var markConsumed: Bool
    public var markConsumedLabel: String
    public var retryExtraction: Bool
}

/// `item` carries every `ItemRow` field at the top level plus the detail fields.
public struct ItemDetail: Codable, Sendable, Hashable, Identifiable {
    public var row: ItemRow
    public var metaLine: String
    public var byline: String?
    public var site: String?
    public var notes: String?
    public var totalPages: Int?
    public var page: Int?
    public var addedAt: String
    public var metadata: [MetadataLine]
    public var actions: DetailActions
    public var progressCaption: String?

    public var id: String { row.id }

    private enum Keys: String, CodingKey {
        case metaLine, byline, site, notes, totalPages, page, addedAt, metadata, actions, progressCaption
    }

    public init(from decoder: Decoder) throws {
        row = try ItemRow(from: decoder)
        let c = try decoder.container(keyedBy: Keys.self)
        metaLine = try c.decode(String.self, forKey: .metaLine)
        byline = try c.decodeIfPresent(String.self, forKey: .byline)
        site = try c.decodeIfPresent(String.self, forKey: .site)
        notes = try c.decodeIfPresent(String.self, forKey: .notes)
        totalPages = try c.decodeIfPresent(Int.self, forKey: .totalPages)
        page = try c.decodeIfPresent(Int.self, forKey: .page)
        addedAt = try c.decode(String.self, forKey: .addedAt)
        metadata = try c.decode([MetadataLine].self, forKey: .metadata)
        actions = try c.decode(DetailActions.self, forKey: .actions)
        progressCaption = try c.decodeIfPresent(String.self, forKey: .progressCaption)
    }

    public func encode(to encoder: Encoder) throws {
        try row.encode(to: encoder)
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(metaLine, forKey: .metaLine)
        try c.encodeIfPresent(byline, forKey: .byline)
        try c.encodeIfPresent(site, forKey: .site)
        try c.encodeIfPresent(notes, forKey: .notes)
        try c.encodeIfPresent(totalPages, forKey: .totalPages)
        try c.encodeIfPresent(page, forKey: .page)
        try c.encode(addedAt, forKey: .addedAt)
        try c.encode(metadata, forKey: .metadata)
        try c.encode(actions, forKey: .actions)
        try c.encodeIfPresent(progressCaption, forKey: .progressCaption)
    }
}

// MARK: Reader

public struct ReaderSettings: Codable, Sendable, Hashable {
    public var fontSize: String
    public var fontPoints: Double
    public var lineWidth: String
    public var columnPoints: Double
    public var lineHeightFactor: Double
}

public indirect enum Inline: Codable, Sendable, Hashable {
    case text(String)
    case emphasis([Inline])
    case strong([Inline])
    case code(String)
    case link(children: [Inline], href: String)
    case image(src: String?, alt: String)

    private enum Keys: String, CodingKey { case type, value, children, href, src, alt }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "text": self = .text(try c.decode(String.self, forKey: .value))
        case "emphasis": self = .emphasis(try c.decode([Inline].self, forKey: .children))
        case "strong": self = .strong(try c.decode([Inline].self, forKey: .children))
        case "code": self = .code(try c.decode(String.self, forKey: .value))
        case "link":
            self = .link(
                children: try c.decode([Inline].self, forKey: .children),
                href: try c.decode(String.self, forKey: .href))
        case "image":
            self = .image(
                src: try c.decodeIfPresent(String.self, forKey: .src),
                alt: try c.decodeIfPresent(String.self, forKey: .alt) ?? "")
        default: self = .text("")
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .text(let value):
            try c.encode("text", forKey: .type)
            try c.encode(value, forKey: .value)
        case .emphasis(let children):
            try c.encode("emphasis", forKey: .type)
            try c.encode(children, forKey: .children)
        case .strong(let children):
            try c.encode("strong", forKey: .type)
            try c.encode(children, forKey: .children)
        case .code(let value):
            try c.encode("code", forKey: .type)
            try c.encode(value, forKey: .value)
        case .link(let children, let href):
            try c.encode("link", forKey: .type)
            try c.encode(children, forKey: .children)
            try c.encode(href, forKey: .href)
        case .image(let src, let alt):
            try c.encode("image", forKey: .type)
            try c.encodeIfPresent(src, forKey: .src)
            try c.encode(alt, forKey: .alt)
        }
    }
}

public indirect enum Block: Codable, Sendable, Hashable {
    case paragraph([Inline])
    case heading(level: Int, children: [Inline])
    case list(ordered: Bool, items: [[Block]])
    case blockquote([Block])
    case codeBlock(language: String?, text: String)
    case image(src: String?, alt: String)
    case rule

    private enum Keys: String, CodingKey { case type, children, level, ordered, items, language, text, src, alt }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "paragraph": self = .paragraph(try c.decode([Inline].self, forKey: .children))
        case "heading":
            self = .heading(
                level: try c.decode(Int.self, forKey: .level),
                children: try c.decode([Inline].self, forKey: .children))
        case "list":
            self = .list(
                ordered: try c.decode(Bool.self, forKey: .ordered),
                items: try c.decode([[Block]].self, forKey: .items))
        case "blockquote": self = .blockquote(try c.decode([Block].self, forKey: .children))
        case "codeBlock":
            self = .codeBlock(
                language: try c.decodeIfPresent(String.self, forKey: .language),
                text: try c.decode(String.self, forKey: .text))
        case "image":
            self = .image(
                src: try c.decodeIfPresent(String.self, forKey: .src),
                alt: try c.decodeIfPresent(String.self, forKey: .alt) ?? "")
        default: self = .rule
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .paragraph(let children):
            try c.encode("paragraph", forKey: .type)
            try c.encode(children, forKey: .children)
        case .heading(let level, let children):
            try c.encode("heading", forKey: .type)
            try c.encode(level, forKey: .level)
            try c.encode(children, forKey: .children)
        case .list(let ordered, let items):
            try c.encode("list", forKey: .type)
            try c.encode(ordered, forKey: .ordered)
            try c.encode(items, forKey: .items)
        case .blockquote(let children):
            try c.encode("blockquote", forKey: .type)
            try c.encode(children, forKey: .children)
        case .codeBlock(let language, let text):
            try c.encode("codeBlock", forKey: .type)
            try c.encodeIfPresent(language, forKey: .language)
            try c.encode(text, forKey: .text)
        case .image(let src, let alt):
            try c.encode("image", forKey: .type)
            try c.encodeIfPresent(src, forKey: .src)
            try c.encode(alt, forKey: .alt)
        case .rule:
            try c.encode("rule", forKey: .type)
        }
    }
}

public struct ReaderDocument: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var title: String
    public var metaLine: String
    public var lane: String?
    public var laneColour: Int?
    public var url: String?
    public var state: ItemState
    public var restoreFraction: Double
    public var hasContent: Bool
    public var blocks: [Block]
    public var emptyMessage: String?
    public var endLine: String?
    public var settings: ReaderSettings
}

// MARK: Search, settings, results

public struct SnippetPart: Codable, Sendable, Hashable {
    public var text: String
    public var hit: Bool
}

public struct SearchResult: Codable, Sendable, Hashable, Identifiable {
    public var id: String
    public var title: String
    public var medium: Medium
    public var kind: String
    public var state: ItemState
    public var stateLabel: String
    public var lane: String?
    public var laneId: String?
    public var laneColour: Int?
    public var estMinutes: Int?
    public var length: String
    public var canRead: Bool
    public var snippet: [SnippetPart]
    public var snippetPlain: String
    public var score: Double
}

public struct SearchData: Codable, Sendable, Hashable {
    public var query: String
    public var results: [SearchResult]
}

public struct PlacePolicy: Codable, Sendable, Hashable {
    public var place: Place
    public var label: String
    public var kinds: [Medium]
}

public struct KindOption: Codable, Sendable, Hashable, Identifiable {
    public var medium: Medium
    public var label: String
    public var needsLink: Bool
    public var id: Medium { medium }
}

public struct ReaderOption: Codable, Sendable, Hashable, Identifiable {
    public var value: String
    public var label: String
    public var id: String { value }
}

public struct SnoozeOption: Codable, Sendable, Hashable, Identifiable {
    public var preset: String
    public var label: String
    public var id: String { preset }
}

public struct SettingsData: Codable, Sendable, Hashable {
    public var places: [PlacePolicy]
    public var kinds: [KindOption]
    public var reader: ReaderSettings
    public var fontOptions: [ReaderOption]
    public var widthOptions: [ReaderOption]
    public var estimatePresets: [EstimatePreset]
    public var snoozeOptions: [SnoozeOption]
    public var laneColourSlots: [Int]
    public var defaultMinutes: Int
    public var defaultMinutesOptions: [EstimatePreset]
    public var autoFileCaptures: Bool
}

public struct UndoInfo: Codable, Sendable, Hashable {
    public var token: String
    public var label: String
}

public struct Done: Codable, Sendable, Hashable {
    public var id: String?
    public var laneId: String?
    public var count: Int?
    public var changed: Bool?
    public var message: String?
    public var undo: UndoInfo?
    public var duplicate: Bool?
    public var outcome: String?
}

public struct IngestFailure: Codable, Sendable, Hashable {
    public var file: String
    public var message: String
}

public struct IngestedItem: Codable, Sendable, Hashable {
    public var id: String
    public var url: String
    public var duplicate: Bool
}

public struct IngestReport: Codable, Sendable, Hashable {
    public var captured: Int
    public var duplicates: Int
    public var rejected: [IngestFailure]
    public var retained: Int
    public var items: [IngestedItem]
}

// MARK: Response

/// The answer to one request, decoded by its `type` tag.
public enum CoreResponse: Sendable {
    case bench(BenchData)
    case lanes(LanesData)
    case laneItems(LaneItemsData)
    case inbox(InboxData)
    case library(LibraryData)
    case item(ItemDetail)
    case reader(ReaderDocument)
    case search(SearchData)
    case settings(SettingsData)
    case ok(Done)
    case ingested(IngestReport)
    case widget(path: String, snapshot: WidgetFile)
    case error(String)

    private struct Tag: Decodable { let type: String }
    private struct WidgetBody: Decodable { let path: String; let snapshot: WidgetFile }
    private struct ErrorBody: Decodable { let message: String }

    public static func decode(_ json: String) -> Self {
        decode(Data(json.utf8))
    }

    public static func decode(_ data: Data) -> Self {
        do {
            let decoder = JSONDecoder()
            switch try decoder.decode(Tag.self, from: data).type {
            case "bench": return .bench(try decoder.decode(BenchData.self, from: data))
            case "lanes": return .lanes(try decoder.decode(LanesData.self, from: data))
            case "laneItems": return .laneItems(try decoder.decode(LaneItemsData.self, from: data))
            case "inbox": return .inbox(try decoder.decode(InboxData.self, from: data))
            case "library": return .library(try decoder.decode(LibraryData.self, from: data))
            case "item": return .item(try decoder.decode(ItemDetail.self, from: data))
            case "reader": return .reader(try decoder.decode(ReaderDocument.self, from: data))
            case "search": return .search(try decoder.decode(SearchData.self, from: data))
            case "settings": return .settings(try decoder.decode(SettingsData.self, from: data))
            case "ok": return .ok(try decoder.decode(Done.self, from: data))
            case "ingested": return .ingested(try decoder.decode(IngestReport.self, from: data))
            case "widget":
                let body = try decoder.decode(WidgetBody.self, from: data)
                return .widget(path: body.path, snapshot: body.snapshot)
            case "error": return .error(try decoder.decode(ErrorBody.self, from: data).message)
            case let other: return .error("Unexpected answer from the core (\(other)).")
            }
        } catch {
            return .error("The core's answer could not be read. \(error)")
        }
    }
}

/// Why a call failed: the core's own sentence, or a shape the caller did not expect.
public struct CoreError: Error, LocalizedError, Sendable, Equatable {
    public var message: String
    public var errorDescription: String? { message }

    static func unexpected(_ wanted: String) -> Self { Self(message: "The core answered with something other than \(wanted).") }
}

extension CoreResponse {
    public var asBench: BenchData { get throws { if case .bench(let v) = self { return v }; throw failure("a bench") } }
    public var asLanes: LanesData { get throws { if case .lanes(let v) = self { return v }; throw failure("lanes") } }
    public var asLaneItems: LaneItemsData { get throws { if case .laneItems(let v) = self { return v }; throw failure("a lane") } }
    public var asInbox: InboxData { get throws { if case .inbox(let v) = self { return v }; throw failure("the inbox") } }
    public var asItem: ItemDetail { get throws { if case .item(let v) = self { return v }; throw failure("an item") } }
    public var asReader: ReaderDocument { get throws { if case .reader(let v) = self { return v }; throw failure("a document") } }
    public var asSearch: SearchData { get throws { if case .search(let v) = self { return v }; throw failure("results") } }
    public var asSettings: SettingsData { get throws { if case .settings(let v) = self { return v }; throw failure("settings") } }
    public var asDone: Done { get throws { if case .ok(let v) = self { return v }; throw failure("a confirmation") } }
    public var asIngested: IngestReport { get throws { if case .ingested(let v) = self { return v }; throw failure("an ingest report") } }

    private func failure(_ wanted: String) -> CoreError {
        if case .error(let message) = self { return CoreError(message: message) }
        return .unexpected(wanted)
    }
}
