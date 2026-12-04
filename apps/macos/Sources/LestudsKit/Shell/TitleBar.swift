// The 52 pt app-drawn bar: nav tabs with counts, a drag spacer, the search pill, the gear.
import AppKit
import SwiftUI

struct TitleBar: View {
    let store: AppStore
    let state: ViewState
    var fullscreen = false
    @Environment(\.palette) private var p

    var body: some View {
        HStack(spacing: 8) {
            Color.clear.frame(width: 8, height: 1)
            NavTab(label: "Bench", active: state.view == .bench, id: "nav-bench") {
                store.send(.navigate(.bench))
            }
            NavTab(label: "Inbox", count: state.nav.inboxCount, active: state.view == .inbox, id: "nav-inbox") {
                store.send(.navigate(.inbox))
            }
            NavTab(label: "Review", count: state.nav.reviewCount, active: state.view == .review, id: "nav-review") {
                store.send(.navigate(.review))
            }
            Color.clear
                .contentShape(Rectangle())
                .accessibilityHidden(true)
            SearchPill { store.send(.toggleSearch) }
            GearButton(active: state.view == .settings) { store.send(.navigate(.settings)) }
        }
        .padding(.leading, fullscreen ? Chrome.fullscreenInset : Chrome.windowedInset)
        .padding(.trailing, 20)
        .frame(height: Chrome.barHeight)
        // R3: the whole bar drags the window; a double-click follows the system setting.
        .background(Color(hex: p.ground).gesture(WindowDragGesture()))
        .onTapGesture(count: 2) { TitleBarAction.performDoubleClick() }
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
    let action: () -> Void
    @Environment(\.palette) private var p
    var body: some View {
        Pressable(id: "search-pill", action: action) {
            HStack(spacing: 8) {
                Text("Search everything").ty(Ty.meta)
                    .frame(maxWidth: .infinity, alignment: .leading)
                KeyChip(label: "⌘K", kind: .filled)
            }
            .foregroundStyle(Color(hex: p.muted))
            .padding(.leading, 12).padding(.trailing, 6)
            .frame(width: 220, height: 32)
            .background(RoundedRectangle(cornerRadius: Radius.sm).fill(Color(hex: p.inset0)))
            .contentShape(Rectangle())
        }
    }
}

private struct GearButton: View {
    let active: Bool
    let action: () -> Void
    var body: some View {
        Pressable(id: "open-settings", action: action) { GearFace(active: active) }
    }
}

private struct GearFace: View {
    let active: Bool
    @Environment(\.palette) private var p
    @Environment(\.pressed) private var pressed
    @State private var hover = false
    var body: some View {
        Text("⚙").ty(Ty.label)
            .foregroundStyle(Color(hex: active ? p.text : p.muted))
            .frame(width: 32, height: 32)
            .background {
                let shape = RoundedRectangle(cornerRadius: Radius.sm)
                if active {
                    ZStack {
                        ShadowStack(elevation: .ep, corner: Radius.sm)
                        shape.fill(Color(hex: p.raised))
                    }
                } else if pressed {
                    shape.fill(Color(hex: p.pressed(.l0)))
                } else if hover {
                    shape.fill(Color(hex: p.hover(.l0)))
                }
            }
            .contentShape(Rectangle())
            .onHover { hover = $0 }
            .accessibilityLabel("Settings")
    }
}

/// The banners under the bar: px 20, gap 6, pb 8.
struct Banners: View {
    let banners: [BannerState]
    var body: some View {
        if !banners.isEmpty {
            VStack(spacing: 6) {
                ForEach(Array(banners.enumerated()), id: \.offset) { _, banner in
                    Banner(tone: banner.tone, text: banner.text)
                }
            }
            .padding(.horizontal, 20)
            .padding(.bottom, 8)
        }
    }
}
