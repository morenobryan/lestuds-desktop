// The 52 pt app-drawn bar: nav tab pills with counts, a drag spacer, the Add button (Bench
// and Inbox), the search field, the gear,
// and a rule beneath.
import AppKit
import SwiftUI

struct TitleBar: View {
    let store: AppStore
    let state: ViewState
    var fullscreen = false
    @Environment(\.palette) private var p

    /// The bar's own width: below these the search field gives way to a magnifier, then the
    /// Add button keeps its room, so no nav label ever truncates.
    @State private var width: CGFloat = 1280

    nonisolated static func compactSearch(width: CGFloat, hasCapture: Bool) -> Bool {
        width < (hasCapture ? 1040 : 760)
    }

    nonisolated static func roomyCapture(width: CGFloat) -> Bool { width >= 880 }

    var body: some View {
        bar(compactSearch: Self.compactSearch(width: width, hasCapture: state.capture != nil))
            .padding(.leading, Chrome.leadingInset(fullscreen: fullscreen))
            .padding(.trailing, 20)
            .frame(height: Chrome.barHeight)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            // R3: the whole bar drags the window; a double-click follows the system setting.
            // The double-click lives on the background only, so it never fires from the
            // Add button or the search field laid over it.
            .background(
                Color(hex: p.ground)
                    .gesture(WindowDragGesture())
                    .onTapGesture(count: 2) { TitleBarAction.performDoubleClick() }
            )
            .overlay(alignment: .bottom) { Rectangle().fill(Color(hex: p.hairlineGround)).frame(height: 1) }
    }

    private func bar(compactSearch: Bool) -> some View {
        HStack(spacing: 4) {
            Color.clear.frame(width: 8, height: 1)
            NavTab(label: state.nav.benchLabel, active: state.view == .bench, id: "nav-bench") {
                store.send(.navigate(.bench))
            }
            NavTab(label: state.nav.inboxLabel, count: state.nav.inboxCount, active: state.view == .inbox, id: "nav-inbox") {
                store.send(.navigate(.inbox))
            }
            NavTab(label: state.nav.libraryLabel, active: state.view == .library, id: "nav-library") {
                store.send(.navigate(.library))
            }
            NavTab(label: state.nav.reviewLabel, count: state.nav.reviewCount, active: state.view == .review, id: "nav-review") {
                store.send(.navigate(.review))
            }
            Spacer(minLength: 8)
            // Rust gates the Add button to Bench and Inbox.
            if let capture = state.capture {
                TitleActions(store: store, strip: capture, roomy: Self.roomyCapture(width: width))
                    .padding(.trailing, 8)
            }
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
                Text("⌘K").ty(Ty.meta.with(weight: 700)).foregroundStyle(Color(hex: p.text))
            }
            .foregroundStyle(Color(hex: p.muted))
            .padding(.horizontal, 10)
            .frame(width: 280, height: 30)
            .overlay(RoundedRectangle(cornerRadius: Radius.md).strokeBorder(Color(hex: p.outline), lineWidth: 1))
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
            .tooltip(label)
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
