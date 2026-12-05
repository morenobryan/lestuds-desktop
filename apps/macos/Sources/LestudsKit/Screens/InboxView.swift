// The Inbox screen and its lane picker. Mirrors crates/lestuds-desktop/src/inbox.rs.
// Every string and flag comes from `InboxState`; the capture strip is Task 8's.
import SwiftUI

/// The few presentation choices that depend on a row's flags, kept pure so they are testable.
enum InboxStyle {
    static func checkboxGlyph(inBatch: Bool) -> String { inBatch ? "\u{2611}" : "\u{2610}" }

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
                    if let picker = state.picker {
                        PillButton(label: picker.cancelLabel, id: "cancel-lane-picker") { store.send(.closeLanePicker) }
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
                        InboxRow(store: store, row: row, lanes: state.triageLanes)
                    }
                }
                .padding(6)
                .panel()
                HintLine(keys: state.hints)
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
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 12) {
            Pressable(id: "batch-\(row.id.raw)", action: { store.send(.toggleBatch(row.id)) }) {
                Text(InboxStyle.checkboxGlyph(inBatch: row.inBatch)).ty(Ty.body)
                    .foregroundStyle(Color(hex: row.inBatch ? p.success : p.muted))
                    .frame(width: 32, height: 32)
                    .background(
                        RoundedRectangle(cornerRadius: Radius.sm)
                            .fill(Color(hex: row.inBatch ? p.successTint : p.inset1)))
            }
            VStack(alignment: .leading, spacing: 2) {
                Caps(label: row.mediumCaps, colour: Color(hex: InboxStyle.mediumColour(row.medium, p)))
                Text(row.title.noHyphenBreak).ty(Ty.title).foregroundStyle(Color(hex: p.text))
                Text(row.urlLine).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                Text(row.statusLine).ty(Ty.meta).foregroundStyle(Color(hex: p.muted))
                if let actions = row.actions {
                    HStack(spacing: 8) {
                        PillButton(label: actions.retryLabel, id: "retry-\(row.id.raw)") {
                            store.send(.retryExtraction(row.id))
                        }
                        if let openLink = actions.openLinkLabel {
                            PillButton(label: openLink, id: "open-link-\(row.id.raw)") {
                                store.send(.openInboxLink(row.id))
                            }
                        }
                    }
                    .padding(.top, 4)
                }
            }
            .frame(minWidth: 200, maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 8) {
                ForEach(lanes, id: \.name) { lane in
                    PillButton(label: lane.label, id: "triage-\(row.id.raw)-\(lane.name)") {
                        store.send(InboxStyle.triageItem(row, lane))
                    }
                }
            }
            // The text column gives way first, like GPUI's `flex_1`: the buttons keep their labels.
            .fixedSize(horizontal: true, vertical: false)
            .layoutPriority(1)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .modifier(RowBackground(selected: row.selected))
        .background(
            RoundedRectangle(cornerRadius: Radius.md).fill(row.inBatch ? Color(hex: p.successTint) : .clear)
        )
        .onTapGesture { store.send(.selectInbox(row.id)) }
        .accessibilityIdentifier("inbox-row-\(row.id.raw)")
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
            }
            .padding(12)
        }
        .frame(width: 260)
    }
}
