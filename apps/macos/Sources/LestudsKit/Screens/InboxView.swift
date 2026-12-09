// The Inbox as an arrivals board: one ruled table of captured items waiting to be filed.
// Mirrors crates/lestuds-desktop/src/app/view/inbox.rs. Every word and every show/hide
// decision comes from `InboxState`; the capture field is the title bar's.
import SwiftUI

/// The few presentation choices that depend on a row's flags, kept pure so they are testable.
enum InboxStyle {
    // Both triage commands carry the lane NAME (flow_items.rs matches by name).
    static func triageItem(_ row: InboxRowState, _ lane: TriageLaneState) -> Command {
        .triageItem(id: row.id, section: lane.name)
    }

    static func triageBatch(_ lane: PickerLaneState) -> Command { .triageBatch(section: lane.name) }
}

/// Which columns the table draws at a window width and how wide each is. Kind goes first,
/// then Length, as on the Bench.
struct InboxLayout: Equatable {
    var showsKind = true
    var showsLength = true
    /// Kind is an icon with its name as the tooltip.
    var kind: CGFloat = 84
    var length: CGFloat = 110
    var action: CGFloat = 420
    var tier = BoardTier.wide

    nonisolated static func forWidth(_ width: CGFloat) -> InboxLayout {
        let tier = BoardTier.forWidth(width)
        switch tier {
        case .wide: return InboxLayout(tier: tier)
        case .roomy: return InboxLayout(length: 100, action: 290, tier: tier)
        case .narrow: return InboxLayout(showsKind: false, length: 100, action: 290, tier: tier)
        case .tight: return InboxLayout(showsKind: false, showsLength: false, action: 290, tier: tier)
        }
    }
}

struct InboxView: View {
    let store: AppStore
    let state: InboxState
    @Environment(\.palette) private var p
    @State private var layout = InboxLayout()

    var body: some View {
        VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    heading
                    if let bar = state.batchBar { batchStrip(bar).padding(.top, 16) }
                    board.padding(.top, 20)
                }
                .padding(.horizontal, layout.tier.inset)
                .padding(.top, 20)
                .padding(.bottom, 32)
                .frame(maxWidth: .infinity)
            }
            .overlay(alignment: .bottom) {
                LinearGradient(
                    colors: [Color(hex: p.ground).opacity(0), Color(hex: p.ground)],
                    startPoint: .top, endPoint: .bottom
                )
                .frame(height: 16)
                .allowsHitTesting(false)
            }
            HintLine(
                keys: state.hints,
                more: BannerButton(label: store.state?.nav.shortcutsLabel ?? "") { store.send(.toggleShortcuts) },
                pinned: true, inset: layout.tier.inset)
                .background(Color(hex: p.ground))
        }
        .overlay(alignment: .topTrailing) {
            if let picker = state.picker {
                InboxLanePicker(store: store, picker: picker)
                    .padding(.top, 64)
                    .padding(.trailing, layout.tier.inset)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { layout = InboxLayout.forWidth($0) }
        .accessibilityIdentifier("screen-inbox")
    }

    private var heading: some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(state.heading).ty(Ty.board)
                .foregroundStyle(Color(hex: p.text))
                .accessibilityIdentifier("inbox-heading")
            if let count = state.countLine {
                Text(count).ty(Ty.body.with(size: 14, line: 20)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.muted))
            }
            Spacer(minLength: 0)
        }
    }

    /// A ruled strip above the table while rows are checked.
    private func batchStrip(_ bar: BatchBarState) -> some View {
        VStack(spacing: 0) {
            BoardRule()
            HStack(spacing: 8) {
                Text(bar.countLine).ty(Ty.body.with(size: 14, line: 20, weight: 600)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.text))
                    .padding(.trailing, 6)
                ActionChip(
                    hint: bar.file, label: bar.file.action, keyOnly: false, id: "batch-file"
                ) { store.send(.openLanePicker) }
                QuietChip(label: bar.clearLabel, id: "batch-clear") { store.send(.clearBatch) }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 16).padding(.vertical, 8)
        }
    }

    private var board: some View {
        LazyVStack(spacing: 0) {
            BoardRule()
            columnHeads
            BoardRule()
            if state.rows.isEmpty, let message = state.emptyMessage {
                Text(message).ty(Ty.body).foregroundStyle(Color(hex: p.muted))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16).padding(.vertical, 24)
                BoardRule()
            }
            ForEach(state.rows, id: \.id) { row in
                VStack(spacing: 0) {
                    InboxRow(store: store, row: row, state: state, layout: layout)
                    BoardRule()
                }
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var columnHeads: some View {
        HStack(spacing: 0) {
            BoardHead(label: "", width: 44)
            BoardHead(label: state.columns.title)
            if layout.showsKind { BoardHead(label: state.columns.kind, width: layout.kind) }
            if layout.showsLength { BoardHead(label: state.columns.length, width: layout.length) }
            BoardHead(label: state.columns.action, width: layout.action, trailing: true)
        }
        .frame(height: 36)
    }
}

private struct InboxRow: View {
    let store: AppStore
    let row: InboxRowState
    let state: InboxState
    let layout: InboxLayout
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        HStack(spacing: 0) {
            Pressable(id: "batch-\(row.id.raw)", action: { store.send(.toggleBatch(row.id)) }) {
                BoardCheckbox(checked: row.inBatch)
                    .accessibilityAddTraits(row.inBatch ? .isSelected : [])
            }
            .focusEffectDisabled()
            .padding(.leading, 12).padding(.trailing, 4)
            titleCell
            if layout.showsKind {
                KindCellIcon(medium: row.medium, label: row.kind)
                    .foregroundStyle(Color(hex: p.secondary))
                    .padding(.horizontal, 16)
                    .frame(width: layout.kind, alignment: .leading)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                    .contextMenu {
                        ForEach(state.kinds, id: \.medium) { kind in
                            Button {
                                store.send(.setItemMedium(id: row.id, medium: kind.medium))
                            } label: {
                                if kind.medium == row.medium {
                                    Label(kind.label, systemImage: "checkmark")
                                } else {
                                    Text(kind.label)
                                }
                            }
                        }
                    }
            }
            if layout.showsLength {
                Text(row.length).ty(Ty.body.with(size: 14, line: 20, weight: 400)).monospacedDigit()
                    .foregroundStyle(Color(hex: p.secondary)).lineLimit(1)
                    .padding(.horizontal, 16)
                    .frame(width: layout.length, alignment: .leading)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                    .contextMenu {
                        EstimateMenuItems(
                            store: store, menu: state.estimates, id: row.id, current: row.estMinutes)
                    }
            }
            actionCell
                .padding(.horizontal, 16)
                .frame(width: layout.action, alignment: .trailing)
        }
        .frame(minHeight: 64)
        .modifier(BoardSelectionBackground(selected: row.selected || row.inBatch, hover: hover))
        .contentShape(Rectangle())
        .onHover { hover = $0 }
        .onTapGesture { store.send(.selectInbox(row.id)) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("inbox-row-\(row.id.raw)")
    }

    private var titleCell: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.title.noHyphenBreak).ty(Ty.body.with(size: 16, line: 22, weight: 500))
                .foregroundStyle(Color(hex: p.text))
                .lineLimit(1).truncationMode(.tail)
            Text(row.urlLine).ty(Ty.meta.with(size: 12, line: 16, weight: 400))
                .foregroundStyle(Color(hex: p.muted))
                .lineLimit(1).truncationMode(.middle)
            if row.statusLine != nil || row.actions != nil {
                // The status, and on a row that can recover, the way out, right beside it.
                HStack(spacing: 8) {
                    if let status = row.statusLine {
                        Text(status).ty(Ty.meta.with(size: 12, line: 16, weight: row.failed ? 600 : 400))
                            .foregroundStyle(Color(hex: row.failed ? p.danger : p.muted))
                    }
                    if let actions = row.actions {
                        QuietChip(label: actions.retryLabel, compact: true, id: "retry-\(row.id.raw)") {
                            store.send(.retryExtraction(row.id))
                        }
                        if let openLink = actions.openLinkLabel {
                            QuietChip(label: openLink, compact: true, id: "open-link-\(row.id.raw)") {
                                store.send(.openInboxLink(row.id))
                            }
                        }
                    }
                }
            }
            if let line = row.delete?.confirmLine {
                Text(line).ty(Ty.meta.with(size: 12, line: 16, weight: 400))
                    .foregroundStyle(Color(hex: p.danger))
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The file menu, with its key on the cursor row when Rust offers one, and delete. A
    /// hovered row shows the file menu alone. The menu stays in the tree at every row so
    /// VoiceOver can always reach triage.
    private var actionCell: some View {
        HStack(spacing: 6) {
            fileMenu
            if let delete = row.delete, let hint = row.deleteHint {
                ActionChip(
                    hint: hint, label: delete.label, keyOnly: layout.tier.keyOnlyActions && !delete.armed,
                    ink: delete.armed ? p.danger : nil, id: "inbox-delete-\(row.id.raw)"
                ) { store.send(.deleteItem(row.id)) }
            }
        }
        .fixedSize()
    }

    private var fileMenu: some View {
        let shown = row.selected || hover
        let fileHint = row.selected && !row.inBatch ? state.fileHint : nil
        return Menu {
            ForEach(state.triageLanes, id: \.name) { lane in
                Button {
                    store.send(InboxStyle.triageItem(row, lane))
                } label: {
                    Label {
                        Text(lane.label)
                    } icon: {
                        Image(nsImage: .laneSwatch(hex: p.lane(lane.colour)))
                    }
                }
                .accessibilityIdentifier("triage-\(row.id.raw)-\(lane.name)")
            }
        } label: {
            if let fileHint {
                ActionChipFace(hint: fileHint, keyOnly: layout.tier.keyOnlyActions)
            } else {
                QuietChipFace(label: state.fileLabel)
            }
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(fileHint != nil && layout.tier.keyOnlyActions ? fileHint?.action ?? "" : "")
        .opacity(shown ? 1 : 0)
        .allowsHitTesting(shown)
        .accessibilityLabel(state.fileLabel)
        .accessibilityIdentifier("file-menu-\(row.id.raw)")
    }
}

/// One lane in the picker. The highlighted lane is a filled pill with a border, so the
/// keyboard choice is unmistakable; every row also gets a hover background.
private struct PickerLaneRow: View {
    let lane: PickerLaneState
    @Environment(\.palette) private var p
    @State private var hover = false

    var body: some View {
        HStack(spacing: 8) {
            LaneSwatch(index: lane.colour)
            Text(lane.name)
            Spacer(minLength: 0)
        }
        .ty(Ty.label.with(weight: lane.highlighted ? 600 : 500))
        .foregroundStyle(Color(hex: p.text))
        .padding(.horizontal, 10).padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background {
            if lane.highlighted {
                RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.focusTint))
                RoundedRectangle(cornerRadius: Radius.sm).strokeBorder(Color(hex: p.lamp), lineWidth: 1)
            } else if hover {
                RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset1))
            }
        }
        .contentShape(RoundedRectangle(cornerRadius: Radius.sm))
        .onHover { hover = $0 }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(lane.name)
        .accessibilityAddTraits(lane.highlighted ? .isSelected : [])
    }
}

private struct InboxLanePicker: View {
    let store: AppStore
    let picker: LanePickerState
    @Environment(\.palette) private var p

    var body: some View {
        BoardPopover {
            VStack(alignment: .leading, spacing: 8) {
                Text(picker.title).ty(Ty.meta.with(size: 14, line: 20, weight: 400))
                    .foregroundStyle(Color(hex: p.muted))
                VStack(spacing: 2) {
                    ForEach(picker.lanes, id: \.id) { lane in
                        Pressable(id: "picker-\(lane.id.raw)", action: { store.send(InboxStyle.triageBatch(lane)) }) {
                            PickerLaneRow(lane: lane)
                        }
                        .focusEffectDisabled()
                    }
                    if let message = picker.emptyMessage {
                        Text(message).ty(Ty.meta.with(size: 14, line: 20, weight: 400))
                            .foregroundStyle(Color(hex: p.muted))
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                if let text = picker.newLane {
                    NewLaneField(
                        store: store, text: text, placeholder: picker.newLanePlaceholder,
                        label: picker.newLaneLabel, focus: store.state?.focus == .newLane)
                }
                BoardRule()
                HStack(spacing: 14) {
                    Wrap(spacing: 14, lineSpacing: 2) {
                        ForEach(Array(picker.hints.enumerated()), id: \.offset) { _, hint in
                            HintText(
                                hint: hint, style: Ty.meta.with(size: 12, line: 16, weight: 400),
                                keyColour: Color(hex: p.text))
                        }
                    }
                    .foregroundStyle(Color(hex: p.muted))
                    Spacer(minLength: 0)
                    QuietChip(label: picker.cancelLabel, id: "cancel-lane-picker") { store.send(.closeLanePicker) }
                }
            }
            .padding(12)
        }
        .frame(width: 300)
    }
}

/// The picker's "New lane…" field: Return files the selection into the typed lane, creating
/// it; Escape closes the picker. Rust focuses it for `n` and when there are no lanes yet.
private struct NewLaneField: View {
    let store: AppStore
    let text: TextValue
    let placeholder: String
    let label: String
    /// Whether Rust wants this field focused.
    let focus: Bool
    @Environment(\.palette) private var p
    @State private var model = TextFieldModel()
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "plus").font(.system(size: 11, weight: .semibold))
                .foregroundStyle(Color(hex: p.muted))
            TextField("", text: $model.text, prompt: Text(placeholder).foregroundStyle(Color(hex: p.muted)))
                .textFieldStyle(.plain)
                .ty(Ty.label)
                .foregroundStyle(Color(hex: p.text))
                .focused($focused)
                .onSubmit { store.send(.submit(.newLane)) }
                .accessibilityLabel(label)
                .accessibilityIdentifier("new-lane-field")
        }
        .padding(.horizontal, 10).padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset0)))
        .onAppear {
            model.adopt(text, focused: false)
            if focus { focused = true }
        }
        // Rust's text wins only when its revision rose (R9); typed text goes up as it is.
        .onChange(of: text) { _, value in model.adopt(value, focused: focused) }
        .onChange(of: model.text) {
            if let typed = model.edited() { store.send(.setText(field: .newLane, text: typed)) }
        }
        .onChange(of: focus) { _, now in if now { focused = true } }
        .onChange(of: focused) { _, now in if now, !focus { store.send(.beginEdit(.newLane)) } }
    }
}
