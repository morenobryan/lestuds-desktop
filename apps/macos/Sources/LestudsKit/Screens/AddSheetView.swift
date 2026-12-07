// The Add sheet: a scrim and a centred card to add anything (an article, paper, video, book
// or project). The link comes first and takes focus; once it is pasted Rust reads the page
// and fills the fields the user has not edited. Every word, default and rule comes from
// `AddSheetState`; this view draws it and sends commands. Return saves, ⌘Return saves from
// the description, Esc cancels.
import SwiftUI

struct AddSheetView: View {
    let store: AppStore
    let sheet: AddSheetState
    @Environment(\.palette) private var p
    @FocusState private var focused: AddFieldId?

    /// The field Rust says holds focus.
    private var rustFocus: AddFieldId? { store.state?.focus?.addField }

    var body: some View {
        ZStack {
            Color(hex: p.scrim).opacity(p.scrimAlpha)
                .contentShape(Rectangle())
                .onTapGesture {}
                .accessibilityHidden(true)
            BoardPopover(corner: Radius.lg) {
                VStack(alignment: .leading, spacing: 14) {
                    HStack {
                        Text(sheet.heading).ty(Ty.board.with(size: 24, line: 30))
                        Spacer(minLength: 8)
                        IconButton(symbol: "xmark", label: sheet.cancelLabel, id: "add-close") { store.send(.closeAdd) }
                    }
                    linkField
                    AddField(
                        store: store, field: .title, label: sheet.titleLabel, value: sheet.title,
                        placeholder: sheet.titlePlaceholder, focus: $focused)
                    AddField(
                        store: store, field: .description, label: sheet.descriptionLabel,
                        value: sheet.description, placeholder: sheet.descriptionPlaceholder,
                        multiline: true, focus: $focused)
                    HStack(alignment: .top, spacing: 16) {
                        kindControl
                        AddField(
                            store: store, field: .length, label: sheet.lengthLabel, value: sheet.length,
                            placeholder: sheet.lengthPlaceholder, focus: $focused)
                            .frame(width: 96)
                        laneMenu
                    }
                    if let error = sheet.error { Banner(tone: .error, text: error) }
                    BoardRule()
                    HStack(spacing: 8) {
                        Text(sheet.hint).ty(Ty.meta).foregroundStyle(Color(hex: p.muted)).lineLimit(1)
                        Spacer(minLength: 8)
                        QuietChip(label: sheet.cancelLabel, ink: p.muted, id: "add-cancel") { store.send(.closeAdd) }
                        PrimaryChip(label: sheet.addLabel, id: "add-save") { store.send(.submitAdd) }
                            .opacity(sheet.saving ? 0.5 : 1)
                            .disabled(sheet.saving)
                    }
                }
                .foregroundStyle(Color(hex: p.text))
                .padding(24)
            }
            .frame(width: 560)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("add-sheet")
        }
        // Focus: Rust opens the sheet on the link; a Tab or click moves it and tells Rust, and
        // leaving the link asks Rust to read the page without waiting for the idle timer.
        .onAppear { focused = rustFocus ?? .link }
        .onChange(of: rustFocus) { _, now in if let now, now != focused { focused = now } }
        .onChange(of: focused) { old, now in
            if old == .link, now != .link { store.send(.endEdit(.add(.link))) }
            if let now, now != rustFocus { store.send(.beginEdit(.add(now))) }
        }
    }

    private var linkField: some View {
        VStack(alignment: .leading, spacing: 6) {
            AddField(
                store: store, field: .link, label: sheet.linkLabel, value: sheet.link,
                placeholder: sheet.linkPlaceholder, focus: $focused)
            // The line is always there so the card does not jump while the page is read.
            HStack(spacing: 6) {
                if let status = sheet.status {
                    if status.busy { ProgressView().controlSize(.small).scaleEffect(0.7).frame(width: 14, height: 14) }
                    Text(status.text).ty(Ty.meta)
                        .foregroundStyle(Color(hex: status.tone == .info && !status.busy ? p.starText : p.muted))
                        .lineLimit(2)
                        .accessibilityIdentifier("add-status")
                }
            }
            .frame(minHeight: 16, alignment: .leading)
        }
    }

    private var kindControl: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(sheet.kindLabel).ty(Ty.meta.with(weight: 600)).foregroundStyle(Color(hex: p.muted))
            SegTrack(size: .small) {
                ForEach(sheet.mediums, id: \.medium) { option in
                    Segment(
                        label: option.label, active: option.medium == sheet.medium, size: .small,
                        id: "add-kind-\(option.medium.rawValue)", icon: option.medium
                    ) { store.send(.setAddKind(option.medium)) }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(sheet.kindLabel)
        }
    }

    private var laneMenu: some View {
        let chosen = sheet.lanes.first { $0.id == sheet.lane } ?? sheet.lanes.first
        return VStack(alignment: .leading, spacing: 4) {
            Text(sheet.laneLabel).ty(Ty.meta.with(weight: 600)).foregroundStyle(Color(hex: p.muted))
            Menu {
                ForEach(sheet.lanes, id: \.id) { lane in
                    Button { store.send(.setAddLane(lane.id)) } label: {
                        if let colour = lane.colour {
                            Label {
                                Text(lane.name)
                            } icon: {
                                Image(nsImage: .laneSwatch(hex: p.lane(colour)))
                            }
                        } else {
                            Text(lane.name)
                        }
                    }
                }
            } label: {
                HStack(spacing: 6) {
                    LaneSwatch(index: chosen?.colour)
                    Text(chosen?.name ?? "").ty(Ty.label.with(weight: 500)).lineLimit(1)
                    Image(systemName: "chevron.down").font(.system(size: 9, weight: .bold))
                }
                .foregroundStyle(Color(hex: p.text))
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: 32)
                .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset1)))
                .contentShape(Rectangle())
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .accessibilityLabel(sheet.laneLabel)
            .accessibilityValue(chosen?.name ?? "")
            .accessibilityIdentifier("add-lane")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// One text field of the sheet: a label over a field box. Rust's text wins only when its
/// revision rose (R9); typed text goes up as it is. Return in a one-line field saves; the
/// description is a multi-line editor where Return is a newline.
private struct AddField: View {
    let store: AppStore
    let field: AddFieldId
    let label: String
    let value: TextValue
    let placeholder: String
    var multiline = false
    var focus: FocusState<AddFieldId?>.Binding
    @Environment(\.palette) private var p
    @State private var model = TextFieldModel()

    var body: some View {
        let isFocused = focus.wrappedValue == field
        VStack(alignment: .leading, spacing: 4) {
            Text(label).ty(Ty.meta.with(weight: 600)).foregroundStyle(Color(hex: p.muted))
            FieldBox(parent: .l3, focused: isFocused, compact: true) {
                if multiline {
                    TextEditor(text: $model.text)
                        .scrollContentBackground(.hidden)
                        .focused(focus, equals: field)
                        .frame(height: 64)
                        .padding(.horizontal, -5)
                        .overlay(alignment: .topLeading) {
                            if model.text.isEmpty {
                                Text(placeholder).foregroundStyle(Color(hex: p.muted))
                                    .allowsHitTesting(false).padding(.top, 0)
                            }
                        }
                } else {
                    TextField("", text: $model.text, prompt: Text(placeholder).foregroundStyle(Color(hex: p.muted)))
                        .textFieldStyle(.plain)
                        .focused(focus, equals: field)
                        .onSubmit { store.send(.submit(.add(field))) }
                }
            }
            .accessibilityLabel(label)
            .accessibilityIdentifier("add-\(field.rawValue)")
        }
        .onAppear { model.adopt(value, focused: false) }
        .onChange(of: value) { _, now in model.adopt(now, focused: isFocused) }
        .onChange(of: model.text) {
            if let typed = model.edited() { store.send(.setText(field: .add(field), text: typed)) }
        }
    }
}
