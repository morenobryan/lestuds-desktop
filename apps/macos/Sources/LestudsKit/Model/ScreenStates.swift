// Per-screen mirrors of crates/lestuds-desktop/src/app/view/*.rs, modelled only as far as
// decoding needs. The screen tasks (8-14) build their views on these and may extend them.
// Field names are the Rust serialisation (camelCase). Types that would clash with a Kit
// view take a `State` suffix (ruling F7).
import Foundation

enum Medium: String, Codable, Sendable {
    case article, paper, video, book, project, course, podcast
}

/// A labelled choice. `value` is the wire spelling: decimal minutes ("" = 60+), a place,
/// a lane id ("" = all lanes), a font ("s"/"m"/"l") or a width.
struct SegmentState: Codable, Hashable, Sendable {
    let label: String
    let active: Bool
    let value: String
    /// The full name behind a compact label, for the tooltip and VoiceOver.
    var help: String? = nil
    /// A lane choice's line colour index (Rust computes it); nil for every other segment.
    var colour: Int? = nil
}

// MARK: Bench

struct LaneTabState: Codable, Hashable, Sendable {
    let id: SectionId
    let name: String
    let isFocus: Bool
    let count: Int
    /// No ranked row for this moment: the chip is dimmed and its count hidden.
    let empty: Bool
    let chosen: Bool
    /// The lane's line colour index.
    var colour: Int = 0
}

/// Now, Fits or Later: the board's Status column.
enum BoardStatus: String, Codable, Hashable, Sendable {
    case now, fits, later
}

struct BoardColumnsState: Codable, Hashable, Sendable {
    let fits: String
    let title: String
    let lane: String
    let kind: String
    let status: String
}

/// One departure on the board; the first is the boarding row.
struct BoardRowState: Codable, Hashable, Sendable {
    let id: ItemId
    let title: String
    /// Boarding row only: the fit and any non-default words.
    let sub: String?
    let fits: String
    /// The estimate in minutes, for the Length menu's checkmark; nil while there is none.
    var estMinutes: UInt32? = nil
    let lane: String
    /// The lane's line colour index; nil for an unfiled item.
    var laneColour: Int? = nil
    /// The lane's id, for the Lane cell's context menu; nil for an unfiled item.
    var section: SectionId? = nil
    let inFocus: Bool
    let kind: String
    let medium: Medium
    let status: BoardStatus
    let statusLabel: String
    let progressLabel: String?
    let boarding: Bool
    var selected: Bool
    /// The open action's full name (`Open in Reader`).
    let openLabel: String
    let canReorder: Bool
}

/// The chips on the selected row.
struct RowActionsState: Codable, Hashable, Sendable {
    let open: HintState
    let done: HintState
    let snooze: HintState
}

struct BenchGuideState: Codable, Hashable, Sendable {
    let text: String
    let dismissLabel: String
}

struct BenchState: Codable, Hashable, Sendable {
    let guide: BenchGuideState?
    let sentenceLead: String
    let sentencePlace: String
    /// Only a calendar moment has a caption; one you set yourself is shown by the time control.
    let momentCaption: String?
    let minutesOptions: [SegmentState]
    let placeOptions: [SegmentState]
    let lanes: [LaneTabState]
    /// The kinds the Kind cell's context menu offers.
    var kinds: [CaptureMediumOption] = []
    /// The Length cell's context menu.
    var estimates: EstimateMenuState? = nil
    let minutesCaption: String
    let minutesKey: String
    let placeCaption: String
    let placeKeys: [String]
    let allLanesChosen: Bool
    let allLanesLabel: String
    let otherLanesLabel: String
    let doneLabel: String
    let snoozeLabel: String
    let moveUpLabel: String
    let moveDownLabel: String
    let nextLaneLabel: String
    let focusButtonLabel: String
    let columns: BoardColumnsState
    var board: [BoardRowState]
    /// Names `board`; Rust leaves the rows out while the store holds this key (see `HeldRows`).
    var rowsKey: String = ""
    /// The selected board row, laid over the held rows.
    var selectedId: ItemId? = nil
    let otherLanesBefore: Int?
    let laterBefore: Int?
    let laterLabel: String
    let rowActions: RowActionsState
    let footer: String
    let footerAction: BenchFooterActionState?
    let hints: [HintState]
    let emptyMessage: String?
}

/// The bench footer's "Show on Desk": `place` is what `setPlace` sends.
struct BenchFooterActionState: Codable, Hashable, Sendable {
    let label: String
    let place: String
}

// MARK: Library

struct LibraryColumnsState: Codable, Hashable, Sendable {
    let title: String
    let lane: String
    let kind: String
    let length: String
    let status: String
}

struct LibraryRowState: Codable, Hashable, Sendable {
    let id: ItemId
    let title: String
    /// The site, else the byline; nil when the item has neither.
    let sub: String?
    let lane: String
    /// The lane's line colour index; nil for an unfiled item.
    var laneColour: Int? = nil
    /// The lane's id, for the Lane cell's context menu.
    var section: SectionId? = nil
    let kind: String
    let medium: Medium
    let length: String
    /// The estimate in minutes, for the Length menu's checkmark; nil while there is none.
    var estMinutes: UInt32? = nil
    let statusLabel: String
    let done: Bool
    var selected: Bool
}

struct LibraryState: Codable, Hashable, Sendable {
    let heading: String
    let countLine: String?
    let statusCaption: String
    /// A segment's `value` is what `setLibraryStatus` sends.
    let statusOptions: [SegmentState]
    let laneCaption: String
    /// A segment's `value` is a lane id, empty for all lanes.
    let laneOptions: [SegmentState]
    let columns: LibraryColumnsState
    var rows: [LibraryRowState]
    /// Names `rows`; Rust leaves the rows out while the store holds this key (see `HeldRows`).
    var rowsKey: String = ""
    /// The selected row, laid over the held rows.
    var selectedId: ItemId? = nil
    var kinds: [CaptureMediumOption] = []
    var estimates: EstimateMenuState? = nil
    let hints: [HintState]
    let emptyMessage: String?
}

// MARK: Inbox

/// The Delete button and its confirmation, as Rust built them.
struct DeleteControlState: Codable, Hashable, Sendable {
    /// `Delete…`, or `Confirm delete` once armed.
    let label: String
    let armed: Bool
    let confirmLine: String?
}

struct InboxRowState: Codable, Hashable, Sendable {
    let id: ItemId
    let title: String
    let medium: Medium
    let kind: String
    let length: String
    /// The estimate in minutes, for the Length menu's checkmark; nil while there is none.
    var estMinutes: UInt32? = nil
    let urlLine: String
    let statusLine: String?
    /// Extraction failed: the status line is drawn as a problem.
    let failed: Bool
    var selected: Bool
    let inBatch: Bool
    /// Recovery actions, only on a row whose extraction failed or is retrying.
    var actions: InboxRowActionsState?
    /// Delete, only on the cursor row.
    var delete: DeleteControlState?
    /// The cursor row's delete chip.
    var deleteHint: HintState?
}

struct InboxRowActionsState: Codable, Hashable, Sendable {
    let retryLabel: String
    let openLinkLabel: String?
}

struct PickerLaneState: Codable, Hashable, Sendable {
    let id: SectionId
    let name: String
    let highlighted: Bool
    var colour: Int = 0
}

struct LanePickerState: Codable, Hashable, Sendable {
    let title: String
    let lanes: [PickerLaneState]
    let empty: Bool
    let emptyMessage: String?
    let cancelLabel: String
    let hints: [HintState]
    /// Absent when filing from search, which cannot name a lane.
    let newLane: TextValue?
    let newLanePlaceholder: String
    let newLaneLabel: String
}

struct TriageLaneState: Codable, Hashable, Sendable {
    let name: String
    let label: String
    var colour: Int = 0
}

struct BatchBarState: Codable, Hashable, Sendable {
    let countLine: String
    let file: HintState
    let clearLabel: String
}

struct InboxColumnsState: Codable, Hashable, Sendable {
    let title: String
    let kind: String
    let length: String
    let action: String
}

struct InboxState: Codable, Hashable, Sendable {
    let heading: String
    let countLine: String?
    let columns: InboxColumnsState
    let batchCount: Int
    let batchBar: BatchBarState?
    var rows: [InboxRowState]
    /// Names `rows`; Rust leaves the rows out while the store holds this key (see `HeldRows`).
    var rowsKey: String = ""
    /// The cursor row and its delete controls, laid over the held rows.
    var cursorId: ItemId? = nil
    var cursorDelete: DeleteControlState? = nil
    var cursorDeleteHint: HintState? = nil
    let triageLanes: [TriageLaneState]
    let fileLabel: String
    /// The kinds the Kind cell's context menu offers.
    var kinds: [CaptureMediumOption] = []
    /// The Length cell's context menu.
    var estimates: EstimateMenuState? = nil
    let fileHint: HintState?
    let picker: LanePickerState?
    let hints: [HintState]
    let emptyMessage: String?
}

// MARK: Reader

/// Inline content, flat on the wire: `{type, children | value | href | src, alt}`.
indirect enum InlineState: Hashable, Sendable {
    case text(String)
    case emphasis([InlineState])
    case strong([InlineState])
    case code(String)
    case link(children: [InlineState], href: String)
    case image(src: String?, alt: String)
}

extension InlineState: Codable {
    private enum Keys: String, CodingKey { case type, children, value, href, src, alt }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "text": self = .text(try c.decode(String.self, forKey: .value))
        case "emphasis": self = .emphasis(try c.decode([InlineState].self, forKey: .children))
        case "strong": self = .strong(try c.decode([InlineState].self, forKey: .children))
        case "code": self = .code(try c.decode(String.self, forKey: .value))
        case "link":
            self = .link(
                children: try c.decode([InlineState].self, forKey: .children),
                href: try c.decode(String.self, forKey: .href))
        case "image":
            self = .image(
                src: try c.decodeIfPresent(String.self, forKey: .src),
                alt: try c.decode(String.self, forKey: .alt))
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .type, in: c, debugDescription: "unknown inline \(other)")
        }
    }

    func encode(to encoder: any Encoder) throws {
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
            try c.encode(src, forKey: .src)
            try c.encode(alt, forKey: .alt)
        }
    }
}

/// A reader block, flat on the wire like `InlineState`.
indirect enum BlockState: Hashable, Sendable {
    case paragraph([InlineState])
    case heading(level: Int, children: [InlineState])
    case list(ordered: Bool, items: [[BlockState]])
    case blockquote([BlockState])
    case codeBlock(language: String?, text: String)
    /// `width` and `height` are what the page declared, to reserve space before it loads.
    case image(src: String?, alt: String, width: Int? = nil, height: Int? = nil)
    case table([TableRowState])
    case rule
}

struct TableRowState: Codable, Hashable, Sendable {
    let header: Bool
    let cells: [[InlineState]]
}

extension BlockState: Codable {
    private enum Keys: String, CodingKey {
        case type, children, level, ordered, items, language, text, src, alt, width, height, rows
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        switch try c.decode(String.self, forKey: .type) {
        case "paragraph": self = .paragraph(try c.decode([InlineState].self, forKey: .children))
        case "heading":
            self = .heading(
                level: try c.decode(Int.self, forKey: .level),
                children: try c.decode([InlineState].self, forKey: .children))
        case "list":
            self = .list(
                ordered: try c.decode(Bool.self, forKey: .ordered),
                items: try c.decode([[BlockState]].self, forKey: .items))
        case "blockquote": self = .blockquote(try c.decode([BlockState].self, forKey: .children))
        case "codeBlock":
            self = .codeBlock(
                language: try c.decodeIfPresent(String.self, forKey: .language),
                text: try c.decode(String.self, forKey: .text))
        case "image":
            self = .image(
                src: try c.decodeIfPresent(String.self, forKey: .src),
                alt: try c.decode(String.self, forKey: .alt),
                width: try c.decodeIfPresent(Int.self, forKey: .width),
                height: try c.decodeIfPresent(Int.self, forKey: .height))
        case "table": self = .table(try c.decode([TableRowState].self, forKey: .rows))
        case "rule": self = .rule
        case let other:
            throw DecodingError.dataCorruptedError(
                forKey: .type, in: c, debugDescription: "unknown block \(other)")
        }
    }

    func encode(to encoder: any Encoder) throws {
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
            try c.encode(language, forKey: .language)
            try c.encode(text, forKey: .text)
        case .image(let src, let alt, let width, let height):
            try c.encode("image", forKey: .type)
            try c.encode(src, forKey: .src)
            try c.encode(alt, forKey: .alt)
            try c.encodeIfPresent(width, forKey: .width)
            try c.encodeIfPresent(height, forKey: .height)
        case .table(let rows):
            try c.encode("table", forKey: .type)
            try c.encode(rows, forKey: .rows)
        case .rule:
            try c.encode("rule", forKey: .type)
        }
    }
}

struct RestoreState: Codable, Hashable, Sendable {
    let token: UInt64
    let fraction: Double
}

/// The article body of a reader push. Rust sends it once per opened document and then
/// `null`; `omitted` marks that case so the store can fill the body back in.
struct BlockList: Codable, Hashable, Sendable, ExpressibleByArrayLiteral {
    var items: [BlockState]
    var omitted: Bool

    init(items: [BlockState] = [], omitted: Bool = false) {
        self.items = items
        self.omitted = omitted
    }

    init(arrayLiteral elements: BlockState...) { self.init(items: elements) }

    init(from decoder: any Decoder) throws {
        let c = try decoder.singleValueContainer()
        if c.decodeNil() {
            self.init(items: [], omitted: true)
        } else {
            self.init(items: try c.decode([BlockState].self))
        }
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.singleValueContainer()
        if omitted { try c.encodeNil() } else { try c.encode(items) }
    }
}

struct ReaderState: Codable, Hashable, Sendable {
    let id: ItemId
    let metaLine: String
    let sideMeta: String
    /// The lane the item is filed in, and its line colour index.
    var lane: String? = nil
    var laneColour: Int? = nil
    let progressLabel: String
    let title: String
    /// `omitted` when this push left the body out; see `documentKey`.
    var blocks: BlockList
    /// Names the document `blocks` belongs to; the store reuses the last body with this key.
    let documentKey: String
    let emptyMessage: String?
    let progress: Double
    let fontPoints: Double
    let lineHeight: Double
    let columnWidth: Double
    let fontOptions: [SegmentState]
    let widthOptions: [SegmentState]
    let restore: RestoreState?
    let hints: [HintState]
    let backLabel: String
    /// The article's address; nil when the item has none, which hides Open original.
    let originalUrl: String?
    let openOriginalLabel: String
    let doneLabel: String
    let doneHint: HintState
    let delete: DeleteControlState
    let deleteHint: HintState
    /// The footer line after the last block; nil unless the body loaded.
    let endLine: String?
    let textHint: HintState
    let widthHint: HintState
    let sideCaps: String
    let keysCaps: String
    let imagePrefix: String
    let imageSuffix: String
}

// MARK: Detail

struct DetailActionsState: Codable, Hashable, Sendable {
    let openExternal: Bool
    let markConsumed: Bool
}

struct MetadataLineState: Codable, Hashable, Sendable {
    let label: String
    let value: String
    /// A lane value's line colour index; nil on every other line.
    var colour: Int? = nil
}

struct CardProgressState: Codable, Hashable, Sendable {
    let fraction: Double
    let label: String
}

struct DetailFieldState: Codable, Hashable, Sendable {
    let field: FieldId
    let label: String
    let value: TextValue
    let placeholder: String
    let active: Bool
    let caption: String?
}

struct DetailCardState: Codable, Hashable, Sendable {
    let title: String
    let help: String?
    let progress: CardProgressState?
    let fields: [DetailFieldState]
    let saveLabel: String?
    let saveHint: HintState?
}

struct DetailEmptyState: Codable, Hashable, Sendable {
    let title: String
    let message: String
}

struct DetailState: Codable, Hashable, Sendable {
    let id: ItemId
    let backLabel: String
    let openExternalLabel: String
    let markConsumedLabel: String
    let doneLabel: String
    let title: String
    let medium: Medium
    let metaLine: String
    let byline: String?
    let actions: DetailActionsState
    let metadata: [MetadataLineState]
    let card: DetailCardState?
    let error: String?
    let notice: String?
    let noticeTone: Tone
    let globalError: String?
    let hints: [HintState]
    let delete: DeleteControlState
    let openExternalHint: HintState
    let markConsumedHint: HintState
    let doneHint: HintState
    let deleteHint: HintState
    /// False while a field is edited: the chips then show words, not keys.
    let keysLive: Bool
}

// MARK: Review

enum RunTone: String, Codable, Sendable { case running, finished, failed }

struct RunState: Codable, Hashable, Sendable {
    let message: String
    let tone: RunTone
    let logTail: String?
}

struct ReviewTriggerState: Codable, Hashable, Sendable {
    let caption: String
    let explanation: String
}

struct LinkTargetState: Codable, Hashable, Sendable {
    let label: String
    let url: String
    let text: String
}

struct SuggestionCardState: Codable, Hashable, Sendable {
    let id: SuggestionId
    let title: String
    let lane: String
    var laneColour: Int? = nil
    let kind: String
    let medium: Medium
    let length: String
    let from: String
    let body: String
    let links: [LinkTargetState]
    var selected: Bool
    let acceptLabel: String
    let rejectLabel: String
    let accept: HintState
    let reject: HintState
    /// Accepting deletes or archives: its chip keeps its words at every width.
    let destructive: Bool
    let confirmLine: String?
}

struct VerdictCardState: Codable, Hashable, Sendable {
    let id: VerdictId
    let title: String
    let lane: String
    var laneColour: Int? = nil
    let kind: String
    let from: String
    let body: String
    let links: [LinkTargetState]
    var selected: Bool
    let acceptLabel: String
    let rejectLabel: String
    let accept: HintState
    let reject: HintState
    /// Accepting deletes or archives: its chip keeps its words at every width.
    let destructive: Bool
    let confirmLine: String?
}

struct ReviewColumnsState: Codable, Hashable, Sendable {
    let title: String
    let lane: String
    let kind: String
    let length: String?
    let from: String
    let decision: String
}

struct ReviewState: Codable, Hashable, Sendable {
    let heading: String
    let columns: ReviewColumnsState
    let refreshLabel: String
    let auditLabel: String
    let openLabel: String
    let suggestionsTabLabel: String
    let verdictsTabLabel: String
    let tab: ReviewTab
    let pendingLine: String
    let filters: [SegmentState]
    let trigger: ReviewTriggerState?
    let chooseLaneCaption: String
    let error: String?
    let notice: String?
    let noticeTone: Tone
    let run: RunState?
    var suggestions: [SuggestionCardState]
    var verdicts: [VerdictCardState]
    /// Names both card lists; Rust leaves them out while the store holds this key.
    var rowsKey: String = ""
    var selectedSuggestionId: SuggestionId? = nil
    var selectedVerdictId: VerdictId? = nil
    let emptyMessage: String?
    let hints: [HintState]
}

// MARK: Settings

struct ConnectionState: Codable, Hashable, Sendable {
    let status: String
    let running: Bool
}

struct PortState: Codable, Hashable, Sendable {
    let value: TextValue
    let editing: Bool
    let note: String
    /// True when the note reports a fault (the API is not serving): drawn in the danger ink.
    let noteIsProblem: Bool
}

struct RotateState: Codable, Hashable, Sendable {
    let confirming: Bool
    let confirmation: String
}

struct OriginRowState: Codable, Hashable, Sendable {
    let origin: String
    let target: String
}

struct AutoFileState: Codable, Hashable, Sendable {
    let on: Bool
    let label: String
    let buttonLabel: String
}

struct CalendarState: Codable, Hashable, Sendable {
    let status: String
    let enabled: Bool
    let buttonLabel: String
}

struct ReaderSettingsState: Codable, Hashable, Sendable {
    let fontOptions: [SegmentState]
    let widthOptions: [SegmentState]
}

struct LaneColourOptionState: Codable, Hashable, Sendable {
    let index: Int
    let name: String
}

struct LaneRowState: Codable, Hashable, Sendable {
    let id: SectionId
    let name: String
    /// The colour index as drawn: the chosen one, else the position's.
    let colour: Int
    let colourName: String
    /// The chosen colour index; nil while the lane is on Automatic.
    let chosenColour: Int?
    let count: Int
    let countLabel: String
    let focused: Bool
    let focusLabel: String
    let canMoveUp: Bool
    let canMoveDown: Bool
    let removeLabel: String
    let removeArmed: Bool
    let removeConfirmLine: String?
    /// The name field's text while the lane is being renamed.
    let editing: TextValue?
}

struct LanesState: Codable, Hashable, Sendable {
    let rows: [LaneRowState]
    let colours: [LaneColourOptionState]
    let automaticLabel: String
    let colourHelp: String
    let newLane: TextValue
    let newLaneEditing: Bool
    let newLanePlaceholder: String
    let addLabel: String
    let moveUpHelp: String
    let moveDownHelp: String
    let renameHelp: String
}

struct BackupState: Codable, Hashable, Sendable {
    let last: String
    let retention: String
    let warning: String?
    let error: String?
    let running: Bool
    let buttonLabel: String
}

struct CommandEditorState: Codable, Hashable, Sendable {
    let field: FieldId
    let label: String
    let value: TextValue
    let placeholder: String
    let active: Bool
    let dirty: Bool
    let lossy: Bool
}

struct CommandRowState: Codable, Hashable, Sendable {
    let section: SectionId
    let name: String
    let refresh: CommandEditorState
    let audit: CommandEditorState
    let error: String?
    let notice: String?
}

struct SettingsLabelsState: Codable, Hashable, Sendable {
    let title: String
    let subtitle: String
    let connection: String
    let api: String
    let port: String
    let loopback: String
    let browserToken: String
    let token: String
    let tokenHelp: String
    let pairedBrowsers: String
    let noOrigins: String
    let capture: String
    let autoFile: String
    let defaultSection: String
    let captureHelp: String
    let calendar: String
    let calendarLabel: String
    let calendarHelp: String
    let reader: String
    let readerHelp: String
    let textSize: String
    let lineWidth: String
    let lanes: String
    let lanesHelp: String
    let noSections: String
    let focusTag: String
    let backup: String
    let lastBackup: String
    let retention: String
    let backupHelp: String
    let sectionCommands: String
    let commandsSummary: String
    let commandsHow: String
    let advanced: String
    let unsaved: String
    let lossyWarning: String
    let save: String
    let cancel: String
    let edit: String
    let copy: String
    let rotate: String
    let confirmRotate: String
    let remove: String
    let clear: String
}

struct SettingsBodyState: Codable, Hashable, Sendable {
    let labels: SettingsLabelsState
    let warning: String?
    let connection: ConnectionState
    let port: PortState
    let tokenTail: String
    let tokenDisplay: String
    let rotate: RotateState
    let originsHelp: String
    let origins: [OriginRowState]
    let autoFile: AutoFileState
    let defaultSection: String
    /// The remembered lane's line colour index; nil when none is remembered.
    var defaultSectionColour: Int? = nil
    let calendar: CalendarState
    let reader: ReaderSettingsState
    let lanes: LanesState
    let backup: BackupState
    let commandsHelp: [String]
    let commandRows: [CommandRowState]
    let error: String?
    let notice: String?
    let noticeTone: Tone
}

/// Rust flattens the body beside `loading`: before the first load only `loading` is on
/// the wire, afterwards the body fields sit at the same level.
struct SettingsState: Codable, Hashable, Sendable {
    let loading: String?
    let body: SettingsBodyState?

    private enum Keys: String, CodingKey { case loading, connection }

    init(loading: String?, body: SettingsBodyState?) {
        self.loading = loading
        self.body = body
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        loading = try c.decodeIfPresent(String.self, forKey: .loading)
        body = c.contains(.connection) ? try SettingsBodyState(from: decoder) : nil
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(loading, forKey: .loading)
        try body?.encode(to: encoder)
    }
}

// MARK: Overlays

enum PalettePhase: String, Codable, Sendable {
    case blank, searching, error, noMatches, noMoreResults, results
}

struct SnippetRunState: Codable, Hashable, Sendable {
    let text: String
    let hit: Bool
}

struct PaletteRowState: Codable, Hashable, Sendable {
    let id: ItemId
    let title: String
    let meta: String
    /// The meta line in three parts so the swatch can sit before the lane.
    var metaLead: String = ""
    var metaLane: String = ""
    var metaTail: String = ""
    var laneColour: Int? = nil
    let snippetRuns: [SnippetRunState]
    let selected: Bool
}

struct PaletteState: Codable, Hashable, Sendable {
    let query: TextValue
    let placeholder: String
    let countLabel: String
    let phase: PalettePhase
    let rows: [PaletteRowState]
    let message: String?
    let error: String?
    let notice: String?
    let noticeTone: Tone
    let hints: [HintState]
    let resultsCaps: String
    let openLabel: String?
    let doneLabel: String?
    let delete: DeleteControlState?
    let closeLabel: String
    let escLabel: String
}

struct PairingState: Codable, Hashable, Sendable {
    let clientLine: String
    let expiresLine: String
    let expired: Bool
    let origin: String
    let busy: Bool
    let notice: String?
    let title: String
    let caution: String
    let waitingLabel: String
    let denyLabel: String
    let allowLabel: String
}

// MARK: Shortcuts

struct ShortcutRowState: Codable, Hashable, Sendable {
    let keys: String
    let action: String
}

struct ShortcutGroupState: Codable, Hashable, Sendable {
    let title: String
    let rows: [ShortcutRowState]
}

struct ShortcutsState: Codable, Hashable, Sendable {
    let title: String
    let closeLabel: String
    let footer: String
    let groups: [ShortcutGroupState]
}

/// One footer key hint: the key as typed (set bold) and what it does.
struct HintState: Codable, Hashable, Sendable {
    let key: String
    let action: String
}
