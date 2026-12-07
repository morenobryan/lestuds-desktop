// The estimate sheet: a scrim and a small centred card with one field, prefilled by Rust with
// the current estimate. Rust parses it ("90", "1h30", "1:30"), owns the error sentence and the
// keys: Return saves, Esc cancels. This view draws `EstimateSheetState` and sends commands.
import SwiftUI

struct EstimateSheetView: View {
    let store: AppStore
    let sheet: EstimateSheetState
    @Environment(\.palette) private var p
    @FocusState private var focused: Bool
    @State private var model = TextFieldModel()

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
                        IconButton(symbol: "xmark", label: sheet.cancelLabel, id: "estimate-close") {
                            store.send(.closeEstimate)
                        }
                    }
                    Text(sheet.itemTitle).ty(Ty.body).foregroundStyle(Color(hex: p.secondary))
                        .lineLimit(2)
                    VStack(alignment: .leading, spacing: 4) {
                        Text(sheet.label).ty(Ty.meta.with(weight: 600)).foregroundStyle(Color(hex: p.muted))
                        FieldBox(parent: .l3, focused: focused, compact: true) {
                            TextField(
                                "", text: $model.text,
                                prompt: Text(sheet.placeholder).foregroundStyle(Color(hex: p.muted)))
                                .textFieldStyle(.plain)
                                .focused($focused)
                                .onSubmit { store.send(.submit(.estimate)) }
                        }
                        .accessibilityLabel(sheet.label)
                        .accessibilityIdentifier("estimate-field")
                    }
                    if let error = sheet.error { Banner(tone: .error, text: error) }
                    BoardRule()
                    HStack(spacing: 8) {
                        Text(sheet.hint).ty(Ty.meta).foregroundStyle(Color(hex: p.muted)).lineLimit(1)
                        Spacer(minLength: 8)
                        QuietChip(label: sheet.cancelLabel, ink: p.muted, id: "estimate-cancel") {
                            store.send(.closeEstimate)
                        }
                        PrimaryChip(label: sheet.saveLabel, id: "estimate-save") { store.send(.submitEstimate) }
                            .opacity(sheet.saving ? 0.5 : 1)
                            .disabled(sheet.saving)
                    }
                }
                .foregroundStyle(Color(hex: p.text))
                .padding(24)
            }
            .frame(width: 400)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("estimate-sheet")
        }
        .onAppear {
            model.adopt(sheet.field, focused: false)
            focused = true
        }
        .onChange(of: sheet.field) { _, now in model.adopt(now, focused: focused) }
        .onChange(of: model.text) {
            if let typed = model.edited() { store.send(.setText(field: .estimate, text: typed)) }
        }
    }
}
