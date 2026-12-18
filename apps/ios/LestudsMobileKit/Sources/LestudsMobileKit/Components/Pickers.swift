import LestudsCommon
import SwiftUI

/// Estimate presets as chips, plus a custom number of minutes. `minutes` nil means "not set".
struct EstimateChips: View {
    let presets: [EstimatePreset]
    @Binding var minutes: Int?
    @State private var custom = ""
    @FocusState private var customFocused: Bool
    @Environment(\.palette) private var p

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            FlowLayout(spacing: 8) {
                ForEach(presets) { preset in
                    Button {
                        minutes = minutes == preset.minutes ? nil : preset.minutes
                        custom = ""
                        customFocused = false
                    } label: {
                        ChipLabel(title: preset.label, chosen: minutes == preset.minutes)
                    }
                    .buttonStyle(.plain)
                }
            }
            HStack {
                TextField("Custom minutes", text: $custom)
                    .keyboardType(.numberPad)
                    .focused($customFocused)
                    .onChange(of: custom) { _, value in
                        if let parsed = Int(value), parsed > 0 { minutes = parsed } else if value.isEmpty, customFocused { minutes = nil }
                    }
                Text("min").foregroundStyle(Color(hex: p.muted))
            }
        }
        .onAppear { syncCustom() }
    }

    private func syncCustom() {
        if let minutes, !presets.contains(where: { $0.minutes == minutes }) { custom = String(minutes) }
    }
}

/// Eight lane colours and Automatic.
struct LaneColourPicker: View {
    @Binding var selection: Int?
    @Environment(\.palette) private var p

    var body: some View {
        FlowLayout(spacing: 12) {
            Button { selection = nil } label: {
                Text("Automatic")
                    .ty(Ty.meta.with(size: 14, weight: 600), relativeTo: .footnote)
                    .foregroundStyle(Color(hex: selection == nil ? p.onAccent : p.text))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(Capsule().fill(Color(hex: selection == nil ? p.accent : p.inset1)))
                    .overlay(Capsule().strokeBorder(Color(hex: p.outline), lineWidth: 1))
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(selection == nil ? .isSelected : [])
            ForEach(0..<8, id: \.self) { slot in
                Button { selection = slot } label: {
                    ZStack {
                        Circle().fill(Color(hex: p.lane(slot))).frame(width: 30, height: 30)
                        if selection == slot {
                            Image(systemName: "checkmark").font(.footnote.weight(.bold))
                                .foregroundStyle(Color(hex: p.isDark ? p.ground : 0xFFFFFF))
                        }
                    }
                    .frame(width: 44, height: 44)
                    .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Colour \(slot + 1)")
                .accessibilityAddTraits(selection == slot ? .isSelected : [])
            }
        }
    }
}
