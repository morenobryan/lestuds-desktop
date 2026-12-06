// Settings: everyday panels (reader, capture, calendar, lane focus, backup), then an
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

    var body: some View {
        if let content = state.body {
            ScrollView {
                SettingsContent(store: store, s: content)
                    .padding(.horizontal, 40)
                    .padding(.vertical, 12)
                    .frame(maxWidth: 1040)
                    .frame(maxWidth: .infinity)
            }
            .accessibilityIdentifier("screen-settings")
        } else {
            Text(state.loading ?? "")
                .ty(Ty.body.with(size: 14, line: 20))
                .foregroundStyle(Color(hex: p.muted))
                .padding(24)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .accessibilityIdentifier("screen-settings")
        }
    }
}

// MARK: - Pieces

/// GPUI `text_sm`: 14/20 body copy.
@MainActor private extension Text {
    func copy(_ colour: UInt32) -> some View {
        ty(Ty.body.with(size: 14, line: 20)).foregroundStyle(Color(hex: colour))
    }
}

private struct SettingsCard<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(title).ty(Ty.section.with(size: 22, line: 28))
            content
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 22)
        .frame(maxWidth: .infinity, alignment: .leading)
        .panel()
    }
}

/// A label, a value and trailing controls on one line.
private struct LabelRow<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View { HStack(spacing: 8) { content } }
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
    var id: String

    @State private var model = TextFieldModel()
    @FocusState private var focused: Bool
    @State private var selection: TextSelection?

    var body: some View {
        FieldBox(focused: focused, compact: true) {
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
        .onAppear { model.adopt(value, focused: false) }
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
        VStack(alignment: .leading, spacing: 20) {
            header
            if let warning = s.warning { Banner(tone: .info, text: warning, settings: true) }
            ForEach(Self.everydayPanels, id: \.self) { panel(panel: $0) }
            Text(s.labels.advanced).ty(Ty.heading.with(size: 22, line: 28))
                .padding(.top, 12)
                .accessibilityAddTraits(.isHeader)
            ForEach(Self.advancedPanels, id: \.self) { panel(panel: $0) }
            if let error = s.error { Banner(tone: .error, text: error, settings: true) }
            if let notice = s.notice { Banner(tone: s.noticeTone, text: notice, settings: true) }
        }
    }

    /// A panel of the Settings scroll.
    enum Panel: Hashable, Sendable {
        case reader, capture, calendar, focus, backup
        case connection, token, origins, commands
    }

    /// The panels people reach for every day, in reading order.
    nonisolated static let everydayPanels: [Panel] = [.reader, .capture, .calendar, .focus, .backup]
    /// The panels behind the Advanced heading.
    nonisolated static let advancedPanels: [Panel] = [.connection, .token, .origins, .commands]

    @ViewBuilder private func panel(panel: Panel) -> some View {
        switch panel {
        case .reader: reader
        case .capture: capture
        case .calendar: calendar
        case .focus: focus
        case .backup: backup
        case .connection: connection
        case .token: token
        case .origins: origins
        case .commands: commands
        }
    }

    /// What the token row shows: the masked display only.
    nonisolated static func tokenText(_ s: SettingsBodyState) -> String { s.tokenDisplay }

    private func muted(_ text: String) -> some View { Text(text).copy(p.muted) }

    private var header: some View {
        HStack {
            Text(s.labels.title).ty(Ty.heading)
            Spacer()
            muted(s.labels.subtitle)
        }
    }

    private var connection: some View {
        SettingsCard(title: s.labels.connection) {
            LabelRow {
                muted(s.labels.api)
                Text(s.connection.status).copy(s.connection.running ? p.success : p.danger)
            }
            LabelRow {
                muted(s.labels.port)
                NativeField(
                    store: store, field: .port, value: s.port.value, placeholder: "",
                    active: s.port.editing, fitsText: true, id: "settings-port")
                if s.port.editing {
                    TextButton(label: s.labels.save, id: "save-port") { store.send(.submit(.port)) }
                    TextButton(label: s.labels.cancel, tone: .muted, id: "cancel-port") { store.send(.cancelEdit(.port)) }
                } else {
                    TextButton(label: s.labels.edit, id: "edit-port") { store.send(.beginEdit(.port)) }
                }
            }
            muted(s.labels.loopback)
            if !s.port.note.isEmpty { Text(s.port.note).copy(p.starText) }
        }
    }

    private var token: some View {
        SettingsCard(title: s.labels.browserToken) {
            LabelRow {
                muted(s.labels.token)
                Text(Self.tokenText(s)).copy(p.text)
                TextButton(label: s.labels.copy, id: "copy-token") { store.send(.copyToken) }
            }
            muted(
                s.labels.tokenHelp)
            if s.rotate.confirming {
                VStack(alignment: .leading, spacing: 8) {
                    Text(s.rotate.confirmation).copy(p.danger)
                    HStack(spacing: 8) {
                        Spacer()
                        TextButton(label: s.labels.cancel, tone: .muted, id: "cancel-rotate") { store.send(.cancelRotate) }
                        TextButton(label: s.labels.confirmRotate, id: "confirm-rotate") { store.send(.confirmRotate) }
                    }
                }
                .padding(12)
                .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
            } else {
                HStack { TextButton(label: s.labels.rotate, id: "rotate-token") { store.send(.requestRotate) } }.padding(.leading, -10)
            }
        }
    }

    private var origins: some View {
        SettingsCard(title: s.labels.pairedBrowsers) {
            muted(s.originsHelp)
            VStack(spacing: 8) {
                if s.origins.isEmpty { muted(s.labels.noOrigins).frame(maxWidth: .infinity, alignment: .leading) }
                ForEach(s.origins, id: \.target) { row in
                    HStack(spacing: 12) {
                        Text(row.origin).copy(p.starText)
                        Spacer()
                        TextButton(label: s.labels.remove, tone: .muted, id: "remove-origin-\(row.target)") {
                            store.send(.removeOrigin(row.target))
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
                }
            }
        }
    }

    private var capture: some View {
        SettingsCard(title: s.labels.capture) {
            LabelRow {
                muted(s.labels.autoFile)
                Text(s.autoFile.label).copy(s.autoFile.on ? p.success : p.muted)
                TextButton(label: s.autoFile.buttonLabel, id: "toggle-auto-file") { store.send(.toggleAutoFile) }
            }
            LabelRow {
                muted(s.labels.defaultSection)
                Text(s.defaultSection).copy(p.text)
            }
            muted(s.labels.captureHelp)
        }
    }

    private var calendar: some View {
        SettingsCard(title: s.labels.calendar) {
            LabelRow {
                muted(s.labels.calendarLabel)
                Text(s.calendar.status).copy(s.calendar.enabled ? p.success : p.muted)
                TextButton(label: s.calendar.buttonLabel, id: "toggle-calendar") { store.send(.toggleCalendar) }
            }
            muted(s.labels.calendarHelp)
        }
    }

    private var reader: some View {
        SettingsCard(title: s.labels.reader) {
            Text(s.labels.readerHelp)
                .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
            settingRow(s.labels.textSize) {
                SegTrack(onCard: true, size: .small) {
                    ForEach(s.reader.fontOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, size: .small, id: "reader-font-\(option.value)", help: option.help) {
                            if let command = SettingsCommands.readerFont(option) { store.send(command) }
                        }
                    }
                }
            }
            settingRow(s.labels.lineWidth) {
                SegTrack(onCard: true, size: .small) {
                    ForEach(s.reader.widthOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, size: .small, id: "reader-width-\(option.value)", help: option.help) {
                            if let command = SettingsCommands.readerWidth(option) { store.send(command) }
                        }
                    }
                }
            }
        }
    }

    private func settingRow<Control: View>(_ label: String, @ViewBuilder control: () -> Control) -> some View {
        HStack(spacing: 24) {
            Text(label).ty(Ty.label)
            Spacer()
            control()
        }
        .frame(minHeight: 44)
    }

    private var focus: some View {
        SettingsCard(title: s.labels.sectionFocus) {
            muted(s.labels.focusHelp)
            VStack(spacing: 8) {
                if s.focusRows.isEmpty { muted(s.labels.noSections).frame(maxWidth: .infinity, alignment: .leading) }
                ForEach(s.focusRows, id: \.section) { row in
                    HStack(spacing: 12) {
                        Text(row.name).copy(p.text)
                        if row.focused { Text(s.labels.focusTag).copy(p.success) }
                        Spacer()
                        TextButton(label: row.buttonLabel, id: "focus-\(row.section.raw)") {
                            store.send(.toggleSectionFocus(row.section))
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
                }
            }
        }
    }

    private var backup: some View {
        SettingsCard(title: s.labels.backup) {
            LabelRow {
                muted(s.labels.lastBackup)
                Text(s.backup.last).copy(p.text)
            }
            LabelRow {
                muted(s.labels.retention)
                Text(s.backup.retention).copy(p.text)
            }
            muted(
                s.labels.backupHelp
            )
            if let warning = s.backup.warning { Text(warning).copy(p.starText) }
            if let error = s.backup.error { Text(error).copy(p.danger) }
            HStack { PillButton(label: s.backup.buttonLabel, id: "backup-now") { store.send(.backupNow) }; Spacer(minLength: 0) }
        }
    }

    private var commands: some View {
        SettingsCard(title: s.labels.sectionCommands) {
            muted(s.labels.commandsSummary)
            DisclosureGroup(isExpanded: $showHow) {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(s.commandsHelp.enumerated()), id: \.offset) { _, line in muted(line) }
                }
                .padding(.top, 6)
            } label: {
                Text(s.labels.commandsHow).ty(Ty.label.with(weight: 600))
                    .foregroundStyle(Color(hex: p.accent))
            }
            .accessibilityIdentifier("commands-how")
            if s.commandRows.isEmpty { muted(s.labels.noSections) }
            ForEach(s.commandRows, id: \.section) { row in
                VStack(alignment: .leading, spacing: 8) {
                    Text(row.name).copy(p.text)
                    editor(row.refresh, slug: "\(row.section.raw)-refresh")
                    editor(row.audit, slug: "\(row.section.raw)-audit")
                    if let error = row.error { Text(error).copy(p.danger) }
                    if let notice = row.notice { Text(notice).copy(p.success) }
                }
                .padding(12)
                .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
            }
        }
    }

    private func editor(_ e: CommandEditorState, slug: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                muted(e.label)
                if e.dirty { Text(s.labels.unsaved).copy(p.starText) }
                Spacer()
                TextButton(label: s.labels.save, id: "save-command-\(slug)") { store.send(.saveCommand(e.field)) }
                TextButton(label: s.labels.clear, tone: .muted, id: "clear-command-\(slug)") { store.send(.clearCommand(e.field)) }
            }
            NativeField(
                store: store, field: e.field, value: e.value, placeholder: e.placeholder,
                active: e.active, wraps: true, id: "command-\(slug)")
            if e.lossy {
                Text(
                    s.labels.lossyWarning
                ).copy(p.starText)
            }
        }
    }
}
