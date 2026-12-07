// Codable mirrors of crates/lestuds-desktop/src/app/view_state.rs. Rust decides every
// value; Swift only decodes and draws. Types that would clash with a Kit view take a
// `State` suffix (ruling F7).
import Foundation

/// A core id. It crosses as the UUID string Rust wrote and is sent back verbatim.
struct Uid: Codable, Hashable, Sendable {
    let raw: String

    init(raw: String) { self.raw = raw }

    init(from decoder: any Decoder) throws {
        raw = try decoder.singleValueContainer().decode(String.self)
    }

    func encode(to encoder: any Encoder) throws {
        var container = encoder.singleValueContainer()
        try container.encode(raw)
    }
}

typealias ItemId = Uid
typealias SectionId = Uid
typealias SuggestionId = Uid
typealias VerdictId = Uid

/// The active screen (`View` in Rust).
enum Screen: String, Codable, Sendable {
    case bench, inbox, library, reader, review, detail, settings
}

/// Banner colouring.
enum Tone: String, Codable, Sendable {
    case info, notice, error
}

/// A text value Swift may adopt when `revision` increases (R9).
struct TextValue: Codable, Hashable, Sendable {
    let text: String
    let revision: UInt64
}

/// Which banner a dismiss applies to (mirrors Rust's `BannerKind`).
enum BannerKind: String, Codable, Sendable { case api, error, notice }

struct BannerState: Codable, Hashable, Sendable {
    let tone: Tone
    let text: String
    /// Set on the chrome banners Rust builds; the Detail screen's own banners leave it nil.
    var kind: BannerKind?
    /// The close button's accessible name; nil when the banner cannot be dismissed.
    var dismissLabel: String?
    /// The banner's one action button (`Undo ⌘Z`).
    var actionLabel: String?
}

struct Nav: Codable, Hashable, Sendable {
    let inboxCount: Int?
    let reviewCount: Int?
    let benchLabel: String
    let inboxLabel: String
    let libraryLabel: String
    let reviewLabel: String
    let searchLabel: String
    let settingsLabel: String
    let shortcutsLabel: String
}

/// The title bar's Add button and the Extract and Refresh buttons beside it.
struct CaptureStripState: Codable, Hashable, Sendable {
    let extracting: Bool
    let addLabel: String
    let addHelp: String
    let extractLabel: String
    let refreshLabel: String
    let extractHelp: String
    let refreshHelp: String
    let extractingLabel: String
}

struct CaptureMediumOption: Codable, Hashable, Sendable {
    let medium: Medium
    let label: String
}

/// One text field of the Add sheet, in focus order.
enum AddFieldId: String, Codable, Sendable, CaseIterable {
    case link, title, description, length
}

/// The line under the link: reading, filled in, unreadable or already saved.
struct AddStatusState: Codable, Hashable, Sendable {
    let tone: Tone
    let text: String
    let busy: Bool
}

/// One lane the Add sheet can file into; the Inbox has no id.
struct AddLaneState: Codable, Hashable, Sendable {
    let id: SectionId?
    let name: String
    let colour: Int?
}

/// The Add sheet, while open. Every word comes from Rust.
struct AddSheetState: Codable, Hashable, Sendable {
    let heading: String
    let linkLabel: String
    let link: TextValue
    let linkPlaceholder: String
    let status: AddStatusState?
    let titleLabel: String
    let title: TextValue
    let titlePlaceholder: String
    let descriptionLabel: String
    let description: TextValue
    let descriptionPlaceholder: String
    let kindLabel: String
    let medium: Medium
    let mediums: [CaptureMediumOption]
    let lengthLabel: String
    let length: TextValue
    let lengthPlaceholder: String
    let laneLabel: String
    let lane: SectionId?
    let lanes: [AddLaneState]
    let error: String?
    let saving: Bool
    let addLabel: String
    let cancelLabel: String
    let hint: String
}

/// One preset in the Length cell's context menu.
struct EstimatePresetState: Codable, Hashable, Sendable {
    let minutes: UInt32
    let label: String
}

/// The Length cell's context menu: presets, Edit estimate…, Clear estimate.
struct EstimateMenuState: Codable, Hashable, Sendable {
    let presets: [EstimatePresetState]
    let editLabel: String
    let clearLabel: String
}

/// The small estimate sheet, while open. Every word comes from Rust.
struct EstimateSheetState: Codable, Hashable, Sendable {
    let heading: String
    let itemTitle: String
    let label: String
    let field: TextValue
    let placeholder: String
    let error: String?
    let saving: Bool
    let saveLabel: String
    let cancelLabel: String
    let hint: String
}

enum CommandKind: String, Codable, Sendable {
    case refresh, audit
}

enum DetailFieldId: String, Codable, Sendable {
    case positionHint, page, totalPages, notes, estimate, progress
}

/// A native text field the front end owns while it is focused.
enum FieldId: Hashable, Sendable {
    case add(AddFieldId)
    case estimate
    case search
    case port
    case command(section: SectionId, kind: CommandKind)
    case detail(DetailFieldId)
    case newLane
    case newLaneSetting
    case laneName(section: SectionId)
}

extension FieldId: Codable {
    private enum Keys: String, CodingKey { case type, section, kind, field }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "add": self = .add(try c.decode(AddFieldId.self, forKey: .field))
        case "estimate": self = .estimate
        case "search": self = .search
        case "port": self = .port
        case "command":
            self = .command(
                section: try c.decode(SectionId.self, forKey: .section),
                kind: try c.decode(CommandKind.self, forKey: .kind))
        case "detail": self = .detail(try c.decode(DetailFieldId.self, forKey: .field))
        case "newLane": self = .newLane
        case "newLaneSetting": self = .newLaneSetting
        case "laneName": self = .laneName(section: try c.decode(SectionId.self, forKey: .section))
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .type, in: c, debugDescription: "unknown field type \(other)")
        }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        switch self {
        case .add(let field):
            try c.encode("add", forKey: .type)
            try c.encode(field, forKey: .field)
        case .estimate: try c.encode("estimate", forKey: .type)
        case .search: try c.encode("search", forKey: .type)
        case .port: try c.encode("port", forKey: .type)
        case .command(let section, let kind):
            try c.encode("command", forKey: .type)
            try c.encode(section, forKey: .section)
            try c.encode(kind, forKey: .kind)
        case .detail(let field):
            try c.encode("detail", forKey: .type)
            try c.encode(field, forKey: .field)
        case .newLane: try c.encode("newLane", forKey: .type)
        case .newLaneSetting: try c.encode("newLaneSetting", forKey: .type)
        case .laneName(let section):
            try c.encode("laneName", forKey: .type)
            try c.encode(section, forKey: .section)
        }
    }
}

/// Everything the front end needs to draw one frame.
struct ViewState: Codable, Hashable, Sendable {
    let view: Screen
    let windowTitle: String
    let nav: Nav
    let banners: [BannerState]
    let capture: CaptureStripState?
    let bench: BenchState?
    let inbox: InboxState?
    let library: LibraryState?
    let reader: ReaderState?
    let readerEmpty: String?
    let detail: DetailState?
    let detailEmpty: DetailEmptyState?
    let review: ReviewState?
    let settings: SettingsState?
    let palette: PaletteState?
    let pairing: PairingState?
    let add: AddSheetState?
    var estimate: EstimateSheetState? = nil
    let shortcuts: ShortcutsState?
    let focus: FieldId?
}

extension FieldId {
    /// The Add sheet field this is, if any.
    var addField: AddFieldId? {
        if case .add(let field) = self { return field }
        return nil
    }

    var isCommand: Bool {
        if case .command = self { return true }
        return false
    }
}
