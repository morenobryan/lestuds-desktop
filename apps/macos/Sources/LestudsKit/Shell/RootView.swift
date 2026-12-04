import SwiftUI

struct RootView: View {
    let store: AppStore
    @Environment(\.colorScheme) private var scheme
    @State private var fullscreen = false

    var body: some View {
        let palette = scheme == .dark ? Palette.dark : Palette.light
        ZStack {
            Color(hex: palette.ground)
            if let state = store.state {
                VStack(spacing: 0) {
                    TitleBar(store: store, state: state, fullscreen: fullscreen)
                    Banners(banners: state.banners)
                    // The capture strip (Bench and Inbox) lands with Task 8.
                    switch state.view {
                    case .settings:
                        if let settings = state.settings { SettingsView(store: store, state: settings) }
                    default: PlaceholderView(screen: state.view)
                    }
                }
                // Overlay slots: the palette (Task 12) and the pairing prompt (Task 14).
            }
        }
        .ignoresSafeArea(.container, edges: .top)
        .environment(\.palette, palette)
        .background(WindowConfigurator(title: store.state?.windowTitle, fullscreen: $fullscreen))
    }
}
