// The Length cell's right-click menu, shared by the Bench and the Inbox: the presets (the
// item's own checked), Edit estimate…, and Clear estimate when one is set. Every label and
// preset comes from Rust's `EstimateMenuState`; a preset sends `setItemEstimate`, Edit opens
// the Rust-owned estimate sheet.
import SwiftUI

struct EstimateMenuItems: View {
    let store: AppStore
    let menu: EstimateMenuState?
    let id: ItemId
    let current: UInt32?

    var body: some View {
        if let menu {
            ForEach(menu.presets, id: \.minutes) { preset in
                Button {
                    store.send(.setItemEstimate(id: id, minutes: preset.minutes))
                } label: {
                    if preset.minutes == current {
                        Label(preset.label, systemImage: "checkmark")
                    } else {
                        Text(preset.label)
                    }
                }
            }
            Divider()
            Button(menu.editLabel) { store.send(.openEstimate(id)) }
            if current != nil {
                Button(menu.clearLabel) { store.send(.setItemEstimate(id: id, minutes: nil)) }
            }
        }
    }
}
