// Codable mirror of crates/lestuds-desktop/src/app/command.rs: everything the front end
// can ask for. Encoded as `{"type":"<camelCase>", …fields}`; a payload Rust cannot parse
// is dropped there, never partially applied.
import Foundation

struct Modifiers: Codable, Hashable, Sendable {
    var command = false
    var control = false
    var alt = false
    var shift = false
}

/// One key press, named the way GPUI named it (R8).
struct KeyInput: Codable, Hashable, Sendable {
    var key: String
    var modifiers = Modifiers()
    var isRepeat = false

    private enum CodingKeys: String, CodingKey {
        case key, modifiers
        case isRepeat = "repeat"
    }
}

enum NavTarget: String, Codable, Sendable { case bench, inbox, library, review, settings }
/// Which states the Library lists; the wire spelling Rust's `LibraryStatus` uses.
enum LibraryStatus: String, Codable, Sendable { case active, done, all }
enum Direction: String, Codable, Sendable { case up, down }
enum PlaceChoice: String, Codable, Sendable { case desk, phone, bed }
enum ReviewTab: String, Codable, Sendable { case suggestions, verdicts }
enum ReaderFontSize: String, Codable, Sendable {
    case small = "s", medium = "m", large = "l"
}
enum ReaderLineWidth: String, Codable, Sendable { case narrow, medium, wide }

/// A review row a decision applies to; externally tagged like Rust's enum.
enum ReviewTarget: Hashable, Sendable {
    case suggestion(SuggestionId)
    case verdict(VerdictId)
}

extension ReviewTarget: Codable {
    private enum Keys: String, CodingKey { case suggestion, verdict }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        if let id = try c.decodeIfPresent(SuggestionId.self, forKey: .suggestion) {
            self = .suggestion(id)
        } else {
            self = .verdict(try c.decode(VerdictId.self, forKey: .verdict))
        }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .suggestion(let id): try c.encode(id, forKey: .suggestion)
        case .verdict(let id): try c.encode(id, forKey: .verdict)
        }
    }
}

enum Command: Equatable, Sendable {
    case key(KeyInput)
    case paste(String)
    case navigate(NavTarget)
    case toggleSearch
    case toggleShortcuts
    case dismissBenchGuide
    case showBenchGuide
    case beginEdit(FieldId)
    case endEdit(FieldId)
    case setText(field: FieldId, text: String)
    case submit(FieldId)
    case cancelEdit(FieldId)
    case selectBench(ItemId)
    case openItem(ItemId)
    case completeItem(ItemId)
    case snoozeItem(ItemId)
    case moveItem(id: ItemId, direction: Direction)
    case setItemLane(id: ItemId, section: SectionId)
    case setItemMedium(id: ItemId, medium: Medium)
    case setItemEstimate(id: ItemId, minutes: UInt32?)
    case openEstimate(ItemId)
    case closeEstimate
    case submitEstimate
    case setMinutes(UInt32?)
    case setPlace(PlaceChoice)
    case setLane(SectionId?)
    case cycleLane
    case toggleFocus
    case openAdd
    case closeAdd
    case setAddKind(Medium)
    case setAddLane(SectionId?)
    case submitAdd
    case extract
    case refresh
    case selectInbox(ItemId)
    case selectLibrary(ItemId)
    case openLibraryItem(ItemId)
    case setLibraryStatus(LibraryStatus)
    case setLibraryLane(SectionId?)
    case toggleBatch(ItemId)
    case triageItem(id: ItemId, section: String)
    case triageBatch(section: String)
    case openLanePicker
    case clearBatch
    case closeLanePicker
    case closeReader
    case completeOpen
    case deleteItem(ItemId)
    case dismissBanner(BannerKind)
    case undo
    case retryExtraction(ItemId)
    case openInboxLink(ItemId)
    case setReaderFont(ReaderFontSize)
    case setReaderWidth(ReaderLineWidth)
    case readerScrolled(Double)
    case openLink(String)
    case detailBack
    case detailOpenExternal
    case detailMarkConsumed
    case detailSave
    case reviewTab(ReviewTab)
    case reviewSection(SectionId?)
    case reviewTrigger(CommandKind)
    case reviewAccept(target: ReviewTarget)
    case reviewReject(target: ReviewTarget)
    case selectReview(target: ReviewTarget)
    case searchSelect(ItemId)
    case searchOpen
    case searchDone
    case searchClose
    case requestRotate
    case cancelRotate
    case confirmRotate
    case copyToken
    case removeOrigin(String)
    case toggleAutoFile
    case toggleCalendar
    case toggleSectionFocus(SectionId)
    case createLane(String)
    case renameLane(section: SectionId, name: String)
    case setLaneColour(section: SectionId, colour: UInt8?)
    case moveLane(section: SectionId, direction: Direction)
    case removeLane(SectionId)
    case saveCommand(FieldId)
    case clearCommand(FieldId)
    case backupNow
    case pairingAllow
    case pairingDeny
    case windowActivated
    case windowClosing
}

/// Type-erased `Encodable` for the dynamic field bag of a command.
private struct Field: Encodable {
    private let write: @Sendable (any Encoder) throws -> Void
    init<T: Encodable & Sendable>(_ value: T) { write = { try value.encode(to: $0) } }
    func encode(to encoder: any Encoder) throws { try write(encoder) }
}

private struct WireKey: CodingKey {
    var stringValue: String
    var intValue: Int? { nil }
    init(_ string: String) { stringValue = string }
    init?(stringValue: String) { self.stringValue = stringValue }
    init?(intValue: Int) { nil }
}

extension Command: Encodable {
    /// The wire tag and the payload fields.
    private var wire: (type: String, fields: [String: Field]) {
        switch self {
        case .key(let input):
            // A newtype variant: the key input's fields sit beside the tag.
            return ("key", [
                "key": Field(input.key), "modifiers": Field(input.modifiers),
                "repeat": Field(input.isRepeat),
            ])
        case .paste(let text): return ("paste", ["text": Field(text)])
        case .navigate(let view): return ("navigate", ["view": Field(view)])
        case .toggleSearch: return ("toggleSearch", [:])
        case .toggleShortcuts: return ("toggleShortcuts", [:])
        case .dismissBenchGuide: return ("dismissBenchGuide", [:])
        case .showBenchGuide: return ("showBenchGuide", [:])
        case .beginEdit(let field): return ("beginEdit", ["field": Field(field)])
        case .endEdit(let field): return ("endEdit", ["field": Field(field)])
        case .setText(let field, let text):
            return ("setText", ["field": Field(field), "text": Field(text)])
        case .submit(let field): return ("submit", ["field": Field(field)])
        case .cancelEdit(let field): return ("cancelEdit", ["field": Field(field)])
        case .selectBench(let id): return ("selectBench", ["id": Field(id)])
        case .openItem(let id): return ("openItem", ["id": Field(id)])
        case .completeItem(let id): return ("completeItem", ["id": Field(id)])
        case .snoozeItem(let id): return ("snoozeItem", ["id": Field(id)])
        case .moveItem(let id, let direction):
            return ("moveItem", ["id": Field(id), "direction": Field(direction)])
        case .setItemLane(let id, let section):
            return ("setItemLane", ["id": Field(id), "section": Field(section)])
        case .setItemMedium(let id, let medium):
            return ("setItemMedium", ["id": Field(id), "medium": Field(medium)])
        case .setItemEstimate(let id, let minutes):
            return ("setItemEstimate", ["id": Field(id), "minutes": Field(minutes)])
        case .openEstimate(let id): return ("openEstimate", ["id": Field(id)])
        case .closeEstimate: return ("closeEstimate", [:])
        case .submitEstimate: return ("submitEstimate", [:])
        case .setMinutes(let minutes): return ("setMinutes", ["minutes": Field(minutes)])
        case .setPlace(let place): return ("setPlace", ["place": Field(place)])
        case .setLane(let section): return ("setLane", ["section": Field(section)])
        case .cycleLane: return ("cycleLane", [:])
        case .toggleFocus: return ("toggleFocus", [:])
        case .openAdd: return ("openAdd", [:])
        case .closeAdd: return ("closeAdd", [:])
        case .setAddKind(let medium): return ("setAddKind", ["medium": Field(medium)])
        case .setAddLane(let section): return ("setAddLane", ["section": Field(section)])
        case .submitAdd: return ("submitAdd", [:])
        case .extract: return ("extract", [:])
        case .refresh: return ("refresh", [:])
        case .selectInbox(let id): return ("selectInbox", ["id": Field(id)])
        case .selectLibrary(let id): return ("selectLibrary", ["id": Field(id)])
        case .openLibraryItem(let id): return ("openLibraryItem", ["id": Field(id)])
        case .setLibraryStatus(let status): return ("setLibraryStatus", ["status": Field(status)])
        case .setLibraryLane(let section): return ("setLibraryLane", ["section": Field(section)])
        case .toggleBatch(let id): return ("toggleBatch", ["id": Field(id)])
        case .triageItem(let id, let section):
            return ("triageItem", ["id": Field(id), "section": Field(section)])
        case .triageBatch(let section): return ("triageBatch", ["section": Field(section)])
        case .openLanePicker: return ("openLanePicker", [:])
        case .clearBatch: return ("clearBatch", [:])
        case .closeLanePicker: return ("closeLanePicker", [:])
        case .closeReader: return ("closeReader", [:])
        case .completeOpen: return ("completeOpen", [:])
        case .deleteItem(let id): return ("deleteItem", ["id": Field(id)])
        case .dismissBanner(let kind): return ("dismissBanner", ["kind": Field(kind)])
        case .undo: return ("undo", [:])
        case .retryExtraction(let id): return ("retryExtraction", ["id": Field(id)])
        case .openInboxLink(let id): return ("openInboxLink", ["id": Field(id)])
        case .setReaderFont(let size): return ("setReaderFont", ["size": Field(size)])
        case .setReaderWidth(let width): return ("setReaderWidth", ["width": Field(width)])
        case .readerScrolled(let fraction): return ("readerScrolled", ["fraction": Field(fraction)])
        case .openLink(let url): return ("openLink", ["url": Field(url)])
        case .detailBack: return ("detailBack", [:])
        case .detailOpenExternal: return ("detailOpenExternal", [:])
        case .detailMarkConsumed: return ("detailMarkConsumed", [:])
        case .detailSave: return ("detailSave", [:])
        case .reviewTab(let tab): return ("reviewTab", ["tab": Field(tab)])
        case .reviewSection(let section): return ("reviewSection", ["section": Field(section)])
        case .reviewTrigger(let kind): return ("reviewTrigger", ["kind": Field(kind)])
        case .reviewAccept(let target): return ("reviewAccept", ["target": Field(target)])
        case .reviewReject(let target): return ("reviewReject", ["target": Field(target)])
        case .selectReview(let target): return ("selectReview", ["target": Field(target)])
        case .searchSelect(let id): return ("searchSelect", ["id": Field(id)])
        case .searchOpen: return ("searchOpen", [:])
        case .searchDone: return ("searchDone", [:])
        case .searchClose: return ("searchClose", [:])
        case .requestRotate: return ("requestRotate", [:])
        case .cancelRotate: return ("cancelRotate", [:])
        case .confirmRotate: return ("confirmRotate", [:])
        case .copyToken: return ("copyToken", [:])
        case .removeOrigin(let origin): return ("removeOrigin", ["origin": Field(origin)])
        case .toggleAutoFile: return ("toggleAutoFile", [:])
        case .toggleCalendar: return ("toggleCalendar", [:])
        case .toggleSectionFocus(let section):
            return ("toggleSectionFocus", ["section": Field(section)])
        case .createLane(let name): return ("createLane", ["name": Field(name)])
        case .renameLane(let section, let name):
            return ("renameLane", ["section": Field(section), "name": Field(name)])
        case .setLaneColour(let section, let colour):
            return ("setLaneColour", ["section": Field(section), "colour": Field(colour)])
        case .moveLane(let section, let direction):
            return ("moveLane", ["section": Field(section), "direction": Field(direction)])
        case .removeLane(let section): return ("removeLane", ["section": Field(section)])
        case .saveCommand(let field): return ("saveCommand", ["field": Field(field)])
        case .clearCommand(let field): return ("clearCommand", ["field": Field(field)])
        case .backupNow: return ("backupNow", [:])
        case .pairingAllow: return ("pairingAllow", [:])
        case .pairingDeny: return ("pairingDeny", [:])
        case .windowActivated: return ("windowActivated", [:])
        case .windowClosing: return ("windowClosing", [:])
        }
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: WireKey.self)
        let (type, fields) = wire
        try container.encode(type, forKey: WireKey("type"))
        for (name, value) in fields {
            try container.encode(value, forKey: WireKey(name))
        }
    }

    /// One configured encoder for every call; it is never mutated after creation.
    private static let encoder: JSONEncoder = {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return encoder
    }()

    /// The compact JSON Rust parses. Keys are sorted so the text is deterministic.
    func encoded() throws -> String {
        String(decoding: try Self.encoder.encode(self), as: UTF8.self)
    }

    /// `encoded()` for callers that cannot fail (tests); an unencodable command yields "{}".
    var json: String { (try? encoded()) ?? "{}" }
}
