// Settings: connection, token, paired browsers, capture, calendar, reader, section focus,
// backup and section commands. Mirrors crates/lestuds-desktop/src/settings_view.rs; every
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
                    .frame(maxWidth: 1120)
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
    var width: CGFloat?
    var id: String

    @State private var model = TextFieldModel()
    @FocusState private var focused: Bool

    var body: some View {
        FieldBox(focused: focused) {
            TextField(
                "", text: binding, prompt: Text(placeholder),
                axis: .horizontal
            )
            .textFieldStyle(.plain)
            .focused($focused)
            .accessibilityIdentifier(id)
            .onSubmit { store.send(.submit(field)) }
        }
        .frame(width: width)
        .onAppear { model.adopt(value, focused: false) }
        .onChange(of: value) { _, new in model.adopt(new, focused: focused) }
        .onChange(of: focused) { _, now in
            if now, !active { store.send(.beginEdit(field)) }
        }
        .onChange(of: active) { _, now in
            if now, !focused { focused = true }
            if !now, focused { focused = false }
        }
    }

    private var binding: Binding<String> {
        Binding(
            get: { model.text },
            set: { text in
                model.text = text
                store.send(.setText(field: field, text: text))
            })
    }
}

// MARK: - Content

private struct SettingsContent: View {
    let store: AppStore
    let s: SettingsBodyState
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            header
            if let warning = s.warning { Banner(tone: .info, text: warning) }
            connection
            token
            origins
            capture
            calendar
            reader
            focus
            backup
            commands
            if let error = s.error { Banner(tone: .error, text: error) }
            if let notice = s.notice { Banner(tone: .info, text: notice) }
        }
    }

    private func muted(_ text: String) -> some View { Text(text).copy(p.muted) }

    private var header: some View {
        HStack {
            Text("Settings").ty(Ty.heading)
            Spacer()
            muted("Connection and capture · Esc returns to the bench")
        }
    }

    private var connection: some View {
        SettingsCard(title: "Connection") {
            LabelRow {
                muted("API")
                Text(s.connection.status).copy(s.connection.running ? p.success : p.danger)
            }
            LabelRow {
                muted("Port")
                NativeField(
                    store: store, field: .port, value: s.port.value, placeholder: "",
                    active: s.port.editing, width: 120, id: "settings-port")
                if s.port.editing {
                    PillButton(label: "Save", id: "save-port") { store.send(.submit(.port)) }
                    PillButton(label: "Cancel", id: "cancel-port") { store.send(.cancelEdit(.port)) }
                } else {
                    PillButton(label: "Edit", id: "edit-port") { store.send(.beginEdit(.port)) }
                }
            }
            muted("Loopback only (127.0.0.1).")
            Text(s.port.note).copy(p.starText)
        }
    }

    private var token: some View {
        SettingsCard(title: "Browser token") {
            LabelRow {
                muted("Token")
                Text(s.tokenDisplay).copy(p.text)
                PillButton(label: "Copy", id: "copy-token") { store.send(.copyToken) }
            }
            muted(
                "Copy only for a trusted paired extension or CLI client. The full token never appears here.")
            if s.rotate.confirming {
                VStack(alignment: .leading, spacing: 8) {
                    Text(s.rotate.confirmation).copy(p.danger)
                    HStack(spacing: 8) {
                        Spacer()
                        PillButton(label: "Cancel", id: "cancel-rotate") { store.send(.cancelRotate) }
                        PillButton(label: "Rotate token", id: "confirm-rotate") { store.send(.confirmRotate) }
                    }
                }
                .padding(12)
                .background(RoundedRectangle(cornerRadius: Radius.md).fill(Color(hex: p.inset1)))
            } else {
                HStack { PillButton(label: "Rotate token…", id: "rotate-token") { store.send(.requestRotate) } }
            }
        }
    }

    private var origins: some View {
        SettingsCard(title: "Paired browsers") {
            muted(s.originsHelp)
            VStack(spacing: 8) {
                if s.origins.isEmpty { muted("No browser extensions are paired.").frame(maxWidth: .infinity, alignment: .leading) }
                ForEach(s.origins, id: \.target) { row in
                    HStack(spacing: 12) {
                        Text(row.origin).copy(p.starText)
                        Spacer()
                        PillButton(label: "Remove", id: "remove-origin-\(row.target)") {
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
        SettingsCard(title: "Capture") {
            LabelRow {
                muted("Auto-file captures")
                Text(s.autoFile.label).copy(s.autoFile.on ? p.success : p.muted)
                PillButton(label: s.autoFile.buttonLabel, id: "toggle-auto-file") { store.send(.toggleAutoFile) }
            }
            LabelRow {
                muted("Default section")
                Text(s.defaultSection).copy(p.text)
            }
            muted("Auto-file sends captures to the last used lane; with it off they land in the inbox.")
        }
    }

    private var calendar: some View {
        SettingsCard(title: "Calendar") {
            LabelRow {
                muted("Use calendar free/busy to suggest the moment")
                Text(s.calendar.status).copy(s.calendar.enabled ? p.success : p.muted)
                PillButton(label: s.calendar.buttonLabel, id: "toggle-calendar") { store.send(.toggleCalendar) }
            }
            muted("Reads only when you are busy, on this Mac. Event titles and details are never read or stored.")
        }
    }

    private var reader: some View {
        SettingsCard(title: "Reader") {
            Text("Typography applies immediately and is kept across items and restarts.")
                .ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
            settingRow("Text size") {
                SegTrack(onCard: true) {
                    ForEach(s.reader.fontOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, id: "reader-font-\(option.value)") {
                            if let command = SettingsCommands.readerFont(option) { store.send(command) }
                        }
                    }
                }
            }
            settingRow("Line width") {
                SegTrack(onCard: true) {
                    ForEach(s.reader.widthOptions, id: \.value) { option in
                        Segment(label: option.label, active: option.active, id: "reader-width-\(option.value)") {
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
        SettingsCard(title: "Section focus") {
            muted("Exactly one lane can be the focus; clicking the active star clears it.")
            VStack(spacing: 8) {
                if s.focusRows.isEmpty { muted("No sections yet.").frame(maxWidth: .infinity, alignment: .leading) }
                ForEach(s.focusRows, id: \.section) { row in
                    HStack(spacing: 12) {
                        Text(row.name).copy(p.text)
                        if row.focused { Text("★ focus").copy(p.success) }
                        Spacer()
                        PillButton(label: row.buttonLabel, id: "focus-\(row.section.raw)") {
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
        SettingsCard(title: "Backup") {
            LabelRow {
                muted("Last backup")
                Text(s.backup.last).copy(p.text)
            }
            LabelRow {
                muted("Retention")
                Text(s.backup.retention).copy(p.text)
            }
            muted(
                "A verified copy is written to the data folder's backups directory. The app checks on start and once a day while running; opening Settings only reloads this list. Failures appear here and never block the rest of the app."
            )
            if let warning = s.backup.warning { Text(warning).copy(p.starText) }
            if let error = s.backup.error { Text(error).copy(p.danger) }
            HStack { PillButton(label: s.backup.buttonLabel, id: "backup-now") { store.send(.backupNow) } }
        }
    }

    private var commands: some View {
        SettingsCard(title: "Section commands") {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(s.commandsHelp.enumerated()), id: \.offset) { _, line in muted(line) }
            }
            if s.commandRows.isEmpty { muted("No sections yet.") }
            ForEach(s.commandRows, id: \.section) { row in
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text(row.name).copy(p.text)
                        Spacer()
                        muted(row.idText)
                    }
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
                if e.dirty { Text("unsaved").copy(p.starText) }
                Spacer()
                PillButton(label: "Save", id: "save-command-\(slug)") { store.send(.saveCommand(e.field)) }
                PillButton(label: "Clear", id: "clear-command-\(slug)") { store.send(.clearCommand(e.field)) }
            }
            NativeField(
                store: store, field: e.field, value: e.value, placeholder: e.placeholder,
                active: e.active, id: "command-\(slug)")
            if e.lossy {
                Text(
                    "Stored argv contains whitespace or an empty value. Save without editing keeps it unchanged; editing replaces it."
                ).copy(p.starText)
            }
        }
    }
}
