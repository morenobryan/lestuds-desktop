// The Inbox screen and its lane picker. Mirrors crates/lestuds-desktop/src/inbox.rs.
// Every string and flag comes from `InboxState`; the capture strip is Task 8's.
import SwiftUI

/// The few presentation choices that depend on a row's flags, kept pure so they are testable.
enum InboxStyle {
    /// The checkbox's SF Symbol: a bare square, or the same square filled with a checkmark.
    static func checkboxSymbol(inBatch: Bool) -> String? { inBatch ? "checkmark" : nil }

    static func mediumColour(_ medium: Medium, _ p: Palette) -> UInt32 {
        switch medium {
        case .article: p.article
        case .video: p.video
        case .paper: p.paper
        case .book: p.book
        case .project: p.project
        }
    }

    static func pickerLabel(_ lane: PickerLaneState) -> String {
        (lane.highlighted ? "\u{25B8} " : "  ") + lane.name
    }

    // Both triage commands carry the lane NAME (flow_items.rs matches by name).
    static func triageItem(_ row: InboxRowState, _ lane: TriageLaneState) -> Command {
        .triageItem(id: row.id, section: lane.name)
    }

    static func triageBatch(_ lane: PickerLaneState) -> Command { .triageBatch(section: lane.name) }
}

struct InboxView: View {
    let store: AppStore
    let state: InboxState
    @Environment(\.palette) private var p

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                HStack {
                    Text(state.heading).ty(Ty.heading)
                        .foregroundStyle(Color(hex: p.text))
                        .accessibilityIdentifier("inbox-heading")
                    Spacer()
                }
                if let bar = state.batchBar {
                    HStack(spacing: 8) {
                        PillButton(label: bar.fileLabel, id: "batch-file") { store.send(.openLanePicker) }
                        TextButton(label: bar.clearLabel, tone: .muted, id: "batch-clear") { store.send(.clearBatch) }
                        Spacer()
                    }
                }
                VStack(spacing: 2) {
                    if state.rows.isEmpty, let message = state.emptyMessage {
                        Text(message).ty(Ty.body)
                            .foregroundStyle(Color(hex: p.muted))
                            .padding(24)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    ForEach(state.rows, id: \.id) { row in
                        InboxRow(store: store, row: row, lanes: state.triageLanes, fileLabel: state.fileLabel)
                    }
                }
                .padding(6)
                .panel()
                HintLine(keys: state.hints, more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") {
                    store.send(.toggleShortcuts)
                })
            }
            .padding(.horizontal, 40)
            .padding(.vertical, 12)
            .frame(maxWidth: 1040)
            .overlay(alignment: .topTrailing) {
                if let picker = state.picker {
                    InboxLanePicker(store: store, picker: picker)
                        .padding(.top, 48)
                        .padding(.trailing, 16)
                }
            }
            .frame(maxWidth: .infinity)
        }
        .accessibilityIdentifier("screen-inbox")
    }
}

private struct InboxRow: View {
    let store: AppStore
    let row: InboxRowState
    let lanes: [TriageLaneState]
    let fileLabel: String
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Pressable(id: "batch-\(row.id.raw)", action: { store.send(.toggleBatch(row.id)) }) {
                ZStack {
                    // An empty box keeps a hairline so it reads as a checkbox, not a dot.
                    RoundedRectangle(cornerRadius: Radius.sm)
                        .fill(Color(hex: row.inBatch ? p.accent : p.inset1))
                        .overlay(
                            RoundedRectangle(cornerRadius: Radius.sm)
                                .strokeBorder(Color(hex: p.text).opacity(row.inBatch ? 0 : 0.35), lineWidth: 1.5))
                        .frame(width: 20, height: 20)
                    if let symbol = InboxStyle.checkboxSymbol(inBatch: row.inBatch) {
                        Image(systemName: symbol)
                            .font(.system(size: 11, weight: .bold))
                            .foregroundStyle(Color(hex: p.onAccent))
                    }
                }
                .frame(width: 28, height: 28)
                .accessibilityAddTraits(row.inBatch ? .isSelected : [])
            }
            VStack(alignment: .leading, spacing: 2) {
                Caps(label: row.mediumCaps, colour: Color(hex: InboxStyle.mediumColour(row.medium, p)))
                Text(row.title.noHyphenBreak).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                    .fixedSize(horizontal: false, vertical: true)
                Text(row.urlLine).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                    .lineLimit(1).truncationMode(.middle)
                if let status = row.statusLine {
                    Text(status).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                }
                if let actions = row.actions {
                    HStack(spacing: 2) {
                        TextButton(label: actions.retryLabel, id: "retry-\(row.id.raw)") {
                            store.send(.retryExtraction(row.id))
                        }
                        if let openLink = actions.openLinkLabel {
                            TextButton(label: openLink, id: "open-link-\(row.id.raw)") {
                                store.send(.openInboxLink(row.id))
                            }
                        }
                    }
                    .padding(.leading, -10)
                    .padding(.top, 2)
                }
                if let delete = row.delete {
                    DeleteControlView(control: delete, id: "inbox-delete-\(row.id.raw)") {
                        store.send(.deleteItem(row.id))
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            fileMenu
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .modifier(RowBackground(selected: row.selected || row.inBatch))
        .onHover { hover = $0 }
        .onTapGesture { store.send(.selectInbox(row.id)) }
        .accessibilityIdentifier("inbox-row-\(row.id.raw)")
    }

    /// One "File to…" menu instead of a button per lane per row: a filled pill on the
    /// highlighted row, quiet text on the hovered row, absent elsewhere. The slot keeps its
    /// width so titles do not reflow as the highlight moves.
    private var fileMenu: some View {
        let shown = row.selected || hover
        return Menu {
            ForEach(lanes, id: \.name) { lane in
                Button(lane.label) { store.send(InboxStyle.triageItem(row, lane)) }
                    .accessibilityIdentifier("triage-\(row.id.raw)-\(lane.name)")
            }
        } label: {
            if row.selected {
                PillFace(label: fileLabel)
            } else {
                Text(fileLabel).ty(Ty.label.with(weight: 600)).foregroundStyle(Color(hex: p.accent))
                    .padding(.horizontal, 10).frame(minHeight: 28)
            }
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .opacity(shown ? 1 : 0)
        .allowsHitTesting(shown)
        .accessibilityIdentifier("file-menu-\(row.id.raw)")
    }
}

private struct InboxLanePicker: View {
    let store: AppStore
    let picker: LanePickerState
    @Environment(\.palette) private var p

    var body: some View {
        Overlay {
            VStack(alignment: .leading, spacing: 8) {
                Text(picker.title).ty(Ty.meta.with(size: 14, line: 20, weight: 400))
                    .foregroundStyle(Color(hex: p.muted))
                VStack(spacing: 4) {
                    ForEach(picker.lanes, id: \.id) { lane in
                        ListRow(
                            id: "picker-\(lane.id.raw)", selected: lane.highlighted,
                            action: { store.send(InboxStyle.triageBatch(lane)) }
                        ) {
                            Text(InboxStyle.pickerLabel(lane)).ty(Ty.label)
                                .foregroundStyle(Color(hex: p.text))
                                .padding(.horizontal, 12)
                                .padding(.vertical, 8)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    if let message = picker.emptyMessage {
                        Text(message).ty(Ty.meta.with(size: 14, line: 20, weight: 400))
                            .foregroundStyle(Color(hex: p.muted))
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                HStack {
                    Spacer()
                    TextButton(label: picker.cancelLabel, tone: .muted, id: "cancel-lane-picker") { store.send(.closeLanePicker) }
                }
            }
            .padding(12)
        }
        .frame(width: 260)
    }
}
