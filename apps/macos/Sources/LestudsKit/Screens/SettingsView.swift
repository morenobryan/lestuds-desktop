// Settings: everyday panels (reader, capture, calendar, lanes, backup), then an
// Advanced group (connection, token, paired browsers, lane commands). Mirrors
// crates/lestuds-desktop/src/app/view/settings.rs; every
// dynamic string comes from `SettingsBodyState`. Escape (cancel an edit, then return to
// the Bench) is Rust's, through the root key monitor.
import SwiftUI

/// Segment values to the commands they send (the wire values are Rust's).
enum SettingsCommands {
    static func readerFont(_ segment: SegmentState) -> Command? {
        ReaderFontSize(rawValue: segment.value).map(Command.setReaderFont)
    }

    static func readerWidth(_ segment: SegmentState) -> Command? {
        ReaderLineWidth(rawValue: segment.value).map(Command.setReaderWidth)
    }
}

struct SettingsView: View {
    let store: AppStore
    let state: SettingsState
    @Environment(\.palette) private var p
    @State private var tier = BoardTier.wide

    var body: some View {
        Group {
            if let content = state.body {
                ScrollView {
                    SettingsContent(store: store, s: content)
                        .padding(.horizontal, tier.inset)
                        .padding(.top, 28).padding(.bottom, 48)
                        .frame(maxWidth: 1000, alignment: .leading)
                        .frame(maxWidth: .infinity)
                }
            } else {
                Text(state.loading ?? "")
                    .ty(Ty.body.with(size: 14, line: 20))
                    .foregroundStyle(Color(hex: p.muted))
                    .padding(.horizontal, 48).padding(.top, 28)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { tier = BoardTier.forWidth($0) }
        .accessibilityIdentifier("screen-settings")
    }
}

// MARK: - Pieces

/// GPUI `text_sm`: 14/20 body copy.
@MainActor private extension Text {
    func copy(_ colour: UInt32) -> some View {
        ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: colour))
    }
}

/// A ruled section: a caps head under a hairline, then its rows.
struct SettingsSection<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            BoardSectionHead(label: title, titled: true)
            // One rule above the head; inside, a rule only between neighbours, so the head
            // and what it introduces share no line.
            Group(subviews: content) { subviews in
                ForEach(Array(subviews.enumerated()), id: \.offset) { index, subview in
                    VStack(spacing: 0) {
                        if index > 0 { BoardRule() }
                        subview
                    }
                }
            }
        }
    }
}

/// A ruled setting: the label (and its muted description) on the left, the control on the
/// right, a hairline beneath.
struct SettingRow<Control: View>: View {
    let label: String
    var detail: String?
    /// A lane's line colour index, drawn before the label.
    var swatch: Int?
    @ViewBuilder let control: Control
    @Environment(\.palette) private var p

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .center, spacing: 24) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 8) {
                        LaneSwatch(index: swatch)
                        Text(label).ty(Ty.body.with(size: 15, line: 22, weight: 500))
                            .foregroundStyle(Color(hex: p.text))
                    }
                    if let detail {
                        Text(detail).ty(Ty.body.with(size: 13, line: 18))
                            .foregroundStyle(Color(hex: p.muted))
                    }
                }
                Spacer(minLength: 16)
                HStack(spacing: 8) { control }
            }
            .padding(.vertical, 12)
            .frame(minHeight: 56)
        }
    }
}

/// A muted paragraph under a section head, ruled like a row.
struct SettingNote: View {
    let text: String
    var ink: UInt32?
    @Environment(\.palette) private var p
    var body: some View {
        VStack(spacing: 0) {
            Text(text).ty(Ty.body.with(size: 14, line: 20))
                .foregroundStyle(Color(hex: ink ?? p.muted))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 12)
        }
    }
}

/// A native switch tinted with the text colour, never the accent.
struct SettingSwitch: View {
    let on: Bool
    let label: String
    let id: String
    let toggle: () -> Void
    @Environment(\.palette) private var p

    var body: some View {
        Toggle(isOn: Binding(get: { on }, set: { _ in toggle() })) { EmptyView() }
            .toggleStyle(.switch)
            .labelsHidden()
            .tint(Color(hex: p.text))
            .accessibilityLabel(label)
            .accessibilityIdentifier(id)
    }
}

/// A native text field on the R9 echo: Swift owns the text while focused and adopts
/// Rust's only when its revision is newer. Focus follows Rust's `active`; a click that
/// focuses an inactive field sends `beginEdit`.
private struct NativeField: View {
    let store: AppStore
    let field: FieldId
    let value: TextValue
    let placeholder: String
    let active: Bool
    /// GPUI's port box is as wide as its text (plus the caret while editing).
    var fitsText = false
    /// GPUI wraps long command lines inside the field instead of clipping them.
    var wraps = false
    /// The text is code or data, so it is set in monospace.
    var mono = false
    var id: String

    @State private var model = TextFieldModel()
    @FocusState private var focused: Bool
    @State private var selection: TextSelection?

    var body: some View {
        RuledField(focused: focused, mono: mono) {
            ZStack(alignment: .leading) {
                if fitsText {
                    Text(model.text + (active ? "▌" : "")).hidden().lineLimit(1)
                }
                TextField(
                    "", text: binding, selection: $selection, prompt: Text(placeholder),
                    axis: wraps ? .vertical : .horizontal
                )
                .lineLimit(wraps ? 1...12 : 1...1)
                // GPUI's wrapped command lines sit 22 pt apart; the native field draws 18.
                .lineSpacing(wraps ? 4 : 0)
                .textFieldStyle(.plain)
                .focused($focused)
                .accessibilityIdentifier(id)
                .onSubmit { store.send(.submit(field)) }
            }
        }
        .fixedSize(horizontal: fitsText, vertical: false)
        .onAppear {
            model.adopt(value, focused: false)
            // A field that appears already active (a lane being renamed) takes focus.
            if active { focused = true }
        }
        .onChange(of: value) { _, new in model.adopt(new, focused: focused) }
        .onChange(of: focused) { _, now in
            if now, !active { store.send(.beginEdit(field)) }
            if now { selection = TextSelection(insertionPoint: model.text.endIndex) }
        }
        .onChange(of: active) { _, now in
            if now, !focused { focused = true }
            if !now, focused { focused = false }
            // GPUI puts the caret after the text; AppKit would select it all.
            if now { selection = TextSelection(insertionPoint: model.text.endIndex) }
        }
    }

    private var binding: Binding<String> {
        Binding(
            get: { model.text },
            set: { text in
                model.text = text
                if let sent = model.edited() { store.send(.setText(field: field, text: sent)) }
            })
    }
}

// MARK: - Content

struct SettingsContent: View {
    let store: AppStore
    let s: SettingsBodyState
    @Environment(\.palette) private var p
    /// The technical detail behind `How commands run` starts collapsed.
    @State private var showHow = false

    var body: some View {
        // Lazy: nine panels with dozens of rows and text fields are built as they scroll in,
        // not all when Settings opens.
        LazyVStack(alignment: .leading, spacing: 28) {
            header
            if let warning = s.warning { Banner(tone: .info, text: warning, settings: true) }
            ForEach(Self.everydayPanels, id: \.self) { panel(panel: $0) }
            Text(s.labels.advanced).ty(Ty.board.with(size: 24, line: 30))
                .foregroundStyle(Color(hex: p.text))
                .padding(.top, 20)
                .accessibilityAddTraits(.isHeader)
            ForEach(Self.advancedPanels, id: \.self) { panel(panel: $0) }
            if let error = s.error { Banner(tone: .error, text: error, settings: true) }
            if let notice = s.notice { Banner(tone: s.noticeTone, text: notice, settings: true) }
        }
    }

    /// A panel of the Settings scroll.
    enum Panel: Hashable, Sendable {
        case reader, capture, calendar, lanes, backup, icloud
        case connection, token, origins, commands
    }

    /// The panels people reach for every day, in reading order.
    nonisolated static let everydayPanels: [Panel] = [.reader, .capture, .calendar, .lanes, .backup, .icloud]
    /// The panels behind the Advanced heading.
    nonisolated static let advancedPanels: [Panel] = [.connection, .token, .origins, .commands]

    @ViewBuilder private func panel(panel: Panel) -> some View {
        switch panel {
        case .reader: reader
        case .capture: capture
        case .calendar: calendar
        case .lanes: lanes
        case .backup: backup
        case .icloud: icloud
        case .connection: connection
        case .token: token
        case .origins: origins
        case .commands: commands
        }
    }

    /// What the token row shows: the masked display only.
    nonisolated static func tokenText(_ s: SettingsBodyState) -> String { s.tokenDisplay }

    private func status(_ text: String, _ colour: UInt32) -> some View {
        Text(text).ty(Ty.body.with(size: 14, line: 20, weight: 600)).foregroundStyle(Color(hex: colour))
    }

    private func value(_ text: String) -> some View {
        Text(text).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.text))
    }

    private func mono(_ text: String) -> some View {
        Text(text).font(.system(size: 13, design: .monospaced)).foregroundStyle(Color(hex: p.text))
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(s.labels.title).ty(Ty.board).foregroundStyle(Color(hex: p.text))
                .accessibilityAddTraits(.isHeader)
            Text(s.labels.subtitle).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
            Spacer(minLength: 0)
        }
    }

    private var connection: some View {
        SettingsSection(title: s.labels.connection) {
            SettingRow(label: s.labels.api) {
                status(s.connection.status, s.connection.running ? p.success : p.danger)
            }
            SettingRow(label: s.labels.port) {
                NativeField(
                    store: store, field: .port, value: s.port.value, placeholder: "",
                    active: s.port.editing, fitsText: true, mono: true, id: "settings-port")
                if s.port.editing {
                    QuietChip(label: s.labels.save, id: "save-port") { store.send(.submit(.port)) }
                    QuietChip(label: s.labels.cancel, ink: p.muted, id: "cancel-port") { store.send(.cancelEdit(.port)) }
                } else {
                    QuietChip(label: s.labels.edit, id: "edit-port") { store.send(.beginEdit(.port)) }
                }
            }
            if !s.port.note.isEmpty {
                SettingNote(text: s.port.note, ink: s.port.noteIsProblem ? p.danger : p.text)
            }
            SettingNote(text: s.labels.loopback)
        }
    }

    private var token: some View {
        SettingsSection(title: s.labels.browserToken) {
            SettingRow(label: s.labels.token) {
                mono(Self.tokenText(s))
                QuietChip(label: s.labels.copy, id: "copy-token") { store.send(.copyToken) }
            }
            SettingNote(text: s.labels.tokenHelp)
            if s.rotate.confirming {
                VStack(alignment: .leading, spacing: 10) {
                    Text(s.rotate.confirmation).ty(Ty.body.with(size: 14, line: 20))
                        .foregroundStyle(Color(hex: p.danger))
                    HStack(spacing: 8) {
                        QuietChip(label: s.labels.cancel, ink: p.muted, id: "cancel-rotate") { store.send(.cancelRotate) }
                        QuietChip(label: s.labels.confirmRotate, ink: p.danger, id: "confirm-rotate") { store.send(.confirmRotate) }
                    }
                }
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                SettingRow(label: s.labels.rotate) {
                    QuietChip(label: s.labels.rotate, id: "rotate-token") { store.send(.requestRotate) }
                }
            }
        }
    }

    private var origins: some View {
        SettingsSection(title: s.labels.pairedBrowsers) {
            SettingNote(text: s.originsHelp)
            if s.origins.isEmpty { SettingNote(text: s.labels.noOrigins) }
            ForEach(s.origins, id: \.target) { row in
                SettingRow(label: row.origin) {
                    QuietChip(label: s.labels.remove, ink: p.muted, id: "remove-origin-\(row.target)") {
                        store.send(.removeOrigin(row.target))
                    }
                }
            }
        }
    }

    private var capture: some View {
        SettingsSection(title: s.labels.capture) {
            SettingRow(label: s.labels.autoFile, detail: s.labels.captureHelp) {
                status(s.autoFile.label, s.autoFile.on ? p.text : p.muted)
                SettingSwitch(on: s.autoFile.on, label: s.labels.autoFile, id: "toggle-auto-file") {
                    store.send(.toggleAutoFile)
                }
            }
            SettingRow(label: s.labels.defaultSection) {
                LaneSwatch(index: s.defaultSectionColour)
                value(s.defaultSection)
            }
        }
    }

    private var calendar: some View {
        SettingsSection(title: s.labels.calendar) {
            SettingRow(label: s.labels.calendarLabel, detail: s.labels.calendarHelp) {
                status(s.calendar.status, s.calendar.enabled ? p.text : p.muted)
                SettingSwitch(on: s.calendar.enabled, label: s.labels.calendarLabel, id: "toggle-calendar") {
                    store.send(.toggleCalendar)
                }
            }
        }
    }

    private var reader: some View {
        SettingsSection(title: s.labels.reader) {
            SettingNote(text: s.labels.readerHelp)
            SettingRow(label: s.labels.textSize) {
                SegTrack(size: .small) {
                    ForEach(s.reader.fontOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, size: .small, id: "reader-font-\(option.value)", help: option.help) {
                            if let command = SettingsCommands.readerFont(option) { store.send(command) }
                        }
                    }
                }
            }
            SettingRow(label: s.labels.lineWidth) {
                SegTrack(size: .small) {
                    ForEach(s.reader.widthOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, size: .small, id: "reader-width-\(option.value)", help: option.help) {
                            if let command = SettingsCommands.readerWidth(option) { store.send(command) }
                        }
                    }
                }
            }
        }
    }

    private var lanes: some View {
        SettingsSection(title: s.labels.lanes) {
            SettingNote(text: s.labels.lanesHelp)
            if s.lanes.rows.isEmpty { SettingNote(text: s.labels.noSections) }
            ForEach(s.lanes.rows, id: \.id) { row in
                LaneSettingsRow(store: store, lanes: s.lanes, row: row, focusTag: s.labels.focusTag)
            }
            HStack(spacing: 8) {
                NativeField(
                    store: store, field: .newLaneSetting, value: s.lanes.newLane,
                    placeholder: s.lanes.newLanePlaceholder, active: s.lanes.newLaneEditing,
                    id: "new-lane-setting")
                QuietChip(label: s.lanes.addLabel, id: "add-lane") { store.send(.submit(.newLaneSetting)) }
                Spacer(minLength: 0)
            }
            .padding(.vertical, 12)
        }
    }

    private var backup: some View {
        SettingsSection(title: s.labels.backup) {
            SettingRow(label: s.labels.lastBackup) { value(s.backup.last) }
            SettingRow(label: s.labels.retention) { value(s.backup.retention) }
            SettingNote(text: s.labels.backupHelp)
            if let warning = s.backup.warning { SettingNote(text: warning, ink: p.text) }
            if let error = s.backup.error { SettingNote(text: error, ink: p.danger) }
            HStack {
                QuietChip(label: s.backup.buttonLabel, id: "backup-now") { store.send(.backupNow) }
                Spacer(minLength: 0)
            }
            .padding(.vertical, 12)
        }
    }

    /// Swift-owned platform chrome (M10 ruling R11): see `ICloudSyncCopy`.
    @ViewBuilder private var icloud: some View {
        if let sync = store.sync { ICloudSyncSection(host: sync, model: sync.model) }
    }

    private var commands: some View {
        SettingsSection(title: s.labels.sectionCommands) {
            SettingNote(text: s.labels.commandsSummary)
            DisclosureGroup(isExpanded: $showHow) {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(s.commandsHelp.enumerated()), id: \.offset) { _, line in
                        Text(line).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.muted))
                    }
                }
                .padding(.top, 6)
            } label: {
                Text(s.labels.commandsHow).ty(Ty.label.with(weight: 600))
                    .foregroundStyle(Color(hex: p.text))
            }
            .padding(.vertical, 12)
            .accessibilityIdentifier("commands-how")
            if s.commandRows.isEmpty { SettingNote(text: s.labels.noSections) }
            ForEach(s.commandRows, id: \.section) { row in
                VStack(alignment: .leading, spacing: 10) {
                    Text(row.name).ty(Ty.body.with(size: 15, line: 22, weight: 600))
                        .foregroundStyle(Color(hex: p.text))
                    editor(row.refresh, slug: "\(row.section.raw)-refresh")
                    editor(row.audit, slug: "\(row.section.raw)-audit")
                    if let error = row.error {
                        Text(error).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.danger))
                    }
                    if let notice = row.notice {
                        Text(notice).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.text))
                    }
                }
                .padding(.vertical, 14)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func editor(_ e: CommandEditorState, slug: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(e.label).ty(Ty.label).foregroundStyle(Color(hex: p.text))
                if e.dirty {
                    Text(s.labels.unsaved).ty(Ty.body.with(size: 13, line: 18, weight: 600))
                        .foregroundStyle(Color(hex: p.text))
                }
                Spacer()
                QuietChip(label: s.labels.save, compact: true, id: "save-command-\(slug)") { store.send(.saveCommand(e.field)) }
                QuietChip(label: s.labels.clear, ink: p.muted, compact: true, id: "clear-command-\(slug)") { store.send(.clearCommand(e.field)) }
            }
            NativeField(
                store: store, field: e.field, value: e.value, placeholder: e.placeholder,
                active: e.active, wraps: true, mono: true, id: "command-\(slug)")
            if e.lossy {
                Text(s.labels.lossyWarning).ty(Ty.body.with(size: 13, line: 18))
                    .foregroundStyle(Color(hex: p.muted))
            }
        }
    }
}

/// An input on the board: no fill, a 1 pt outline that becomes a 2 pt text-colour ring in focus.
private struct RuledField<Content: View>: View {
    let focused: Bool
    let mono: Bool
    @ViewBuilder let content: Content
    @Environment(\.palette) private var p

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.sm)
        Group {
            if mono {
                content.font(.system(size: 13, design: .monospaced))
            } else {
                content.ty(Ty.body.with(size: 14, line: 20))
            }
        }
            .foregroundStyle(Color(hex: p.text))
            .tint(Color(hex: p.text))
            .padding(.horizontal, 10).padding(.vertical, 6)
            .overlay(shape.strokeBorder(Color(hex: focused ? p.text : p.outline), lineWidth: focused ? 2 : 1))
    }
}

// MARK: - Lanes

/// One lane in the Lanes panel: colour menu, name (click to rename), count, focus, order and
/// remove. Rust owns every label and every rule; this only draws and sends commands.
private struct LaneSettingsRow: View {
    let store: AppStore
    let lanes: LanesState
    let row: LaneRowState
    let focusTag: String
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .center, spacing: 12) {
                colourMenu
                name
                Spacer(minLength: 16)
                Text(row.countLabel).ty(Ty.body.with(size: 13, line: 18))
                    .foregroundStyle(Color(hex: p.muted))
                if row.focused {
                    Text(focusTag).ty(Ty.body.with(size: 14, line: 20, weight: 600))
                        .foregroundStyle(Color(hex: p.starText))
                }
                QuietChip(label: row.focusLabel, id: "focus-\(row.id.raw)") {
                    store.send(.toggleSectionFocus(row.id))
                }
                IconButton(symbol: "chevron.up", label: lanes.moveUpHelp, id: "lane-up-\(row.id.raw)") {
                    if row.canMoveUp { store.send(.moveLane(section: row.id, direction: .up)) }
                }
                .disabled(!row.canMoveUp).opacity(row.canMoveUp ? 1 : 0.35)
                IconButton(symbol: "chevron.down", label: lanes.moveDownHelp, id: "lane-down-\(row.id.raw)") {
                    if row.canMoveDown { store.send(.moveLane(section: row.id, direction: .down)) }
                }
                .disabled(!row.canMoveDown).opacity(row.canMoveDown ? 1 : 0.35)
                QuietChip(
                    label: row.removeLabel, ink: row.removeArmed ? p.danger : p.muted,
                    id: "remove-lane-\(row.id.raw)"
                ) { store.send(.removeLane(row.id)) }
            }
            if let line = row.removeConfirmLine {
                Text(line).ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: p.danger))
            }
        }
        .padding(.vertical, 12)
        .frame(minHeight: 56)
    }

    @ViewBuilder private var name: some View {
        if let editing = row.editing {
            NativeField(
                store: store, field: .laneName(section: row.id), value: editing, placeholder: "",
                active: true, id: "lane-name-\(row.id.raw)")
        } else {
            Pressable(id: "rename-lane-\(row.id.raw)", action: {
                store.send(.beginEdit(.laneName(section: row.id)))
            }) {
                Text(row.name).ty(Ty.body.with(size: 15, line: 22, weight: 500))
                    .foregroundStyle(Color(hex: p.text))
                    .contentShape(Rectangle())
            }
            .focusEffectDisabled()
            .tooltip(lanes.renameHelp)
            .accessibilityHint(lanes.renameHelp)
        }
    }

    private var colourMenu: some View {
        Menu {
            Picker(lanes.colourHelp, selection: Binding(
                get: { row.chosenColour ?? -1 },
                set: { choice in
                    store.send(.setLaneColour(section: row.id, colour: choice < 0 ? nil : UInt8(choice)))
                }
            )) {
                Text(lanes.automaticLabel).tag(-1)
                ForEach(lanes.colours, id: \.index) { option in
                    Label {
                        Text(option.name)
                    } icon: {
                        Image(nsImage: .laneSwatch(hex: p.lane(option.index)))
                    }
                    .tag(option.index)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            HStack(spacing: 4) {
                LaneSwatch(index: row.colour, size: 14)
                Image(systemName: "chevron.down").font(.system(size: 8, weight: .bold))
                    .foregroundStyle(Color(hex: p.muted))
            }
            .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .tooltip(lanes.colourHelp)
        .accessibilityLabel(lanes.colourHelp)
        .accessibilityValue(row.chosenColour == nil ? lanes.automaticLabel : row.colourName)
        .accessibilityIdentifier("lane-colour-\(row.id.raw)")
    }
}
