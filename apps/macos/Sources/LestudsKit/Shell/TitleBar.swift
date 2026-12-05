// The 52 pt app-drawn bar: nav tabs with counts, a drag spacer, the search pill, the gear.
import AppKit
import SwiftUI

struct TitleBar: View {
    let store: AppStore
    let state: ViewState
    var fullscreen = false
    @Environment(\.palette) private var p

    var body: some View {
        // The search field gives way to a magnifier before any nav label could truncate.
        ViewThatFits(in: .horizontal) {
            bar(compactSearch: false)
            bar(compactSearch: true)
        }
        .padding(.leading, Chrome.leadingInset(fullscreen: fullscreen))
        .padding(.trailing, 20)
        .frame(height: Chrome.barHeight)
        // R3: the whole bar drags the window; a double-click follows the system setting.
        .background(Color(hex: p.ground).gesture(WindowDragGesture()))
        .onTapGesture(count: 2) { TitleBarAction.performDoubleClick() }
    }

    private func bar(compactSearch: Bool) -> some View {
        HStack(spacing: 8) {
            Color.clear.frame(width: 8, height: 1)
            NavTab(label: state.nav.benchLabel, active: state.view == .bench, id: "nav-bench") {
                store.send(.navigate(.bench))
            }
            NavTab(label: state.nav.inboxLabel, count: state.nav.inboxCount, active: state.view == .inbox, id: "nav-inbox") {
                store.send(.navigate(.inbox))
            }
            NavTab(label: state.nav.reviewLabel, count: state.nav.reviewCount, active: state.view == .review, id: "nav-review") {
                store.send(.navigate(.review))
            }
            Spacer(minLength: 8)
            if compactSearch {
                IconButton(symbol: "magnifyingglass", label: state.nav.searchLabel, id: "search-pill") {
                    store.send(.toggleSearch)
                }
            } else {
                SearchPill(label: state.nav.searchLabel) { store.send(.toggleSearch) }
            }
            GearButton(label: state.nav.settingsLabel, active: state.view == .settings) { store.send(.navigate(.settings)) }
        }
    }
}

/// `AppleActionOnDoubleClick`: Maximize zooms, Minimize miniaturizes, anything else does nothing.
enum TitleBarAction {
    @MainActor static func performDoubleClick() {
        let action = UserDefaults.standard.string(forKey: "AppleActionOnDoubleClick") ?? "Maximize"
        switch action {
        case "Maximize": NSApp.keyWindow?.zoom(nil)
        case "Minimize": NSApp.keyWindow?.miniaturize(nil)
        default: break
        }
    }
}

private struct SearchPill: View {
    let label: String
    let action: () -> Void
    @Environment(\.palette) private var p
    var body: some View {
        Pressable(id: "search-pill", action: action) {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").font(.system(size: 12, weight: .semibold))
                Text(label).ty(Ty.meta).lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                KeyChip(label: "⌘K", kind: .filled)
            }
            .foregroundStyle(Color(hex: p.muted))
            .padding(.leading, 12).padding(.trailing, 6)
            .frame(width: 236, height: 32)
            .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset0)))
            .contentShape(Rectangle())
        }
    }
}

private struct GearButton: View {
    let label: String
    let active: Bool
    let action: () -> Void
    var body: some View {
        Pressable(id: "open-settings", action: action) { GearFace(label: label, active: active) }
    }
}

private struct GearFace: View {
    let label: String
    let active: Bool
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @State private var hover = false
    var body: some View {
        Image(systemName: "gearshape")
            .font(.system(size: 14, weight: .semibold))
            .foregroundStyle(Color(hex: active || hover ? p.text : p.muted))
            .frame(width: 32, height: 32)
            .background {
                let shape = RoundedRectangle(cornerRadius: Radius.sm)
                if active {
                    shape.fill(Color(hex: p.inset1))
                } else if pressed {
                    shape.fill(Color(hex: p.pressed(.l0)))
                } else if hover {
                    shape.fill(Color(hex: p.hover(.l0)))
                }
            }
            .contentShape(Rectangle())
            .onHover { hover = $0 }
            .accessibilityLabel(label)
    }
}
