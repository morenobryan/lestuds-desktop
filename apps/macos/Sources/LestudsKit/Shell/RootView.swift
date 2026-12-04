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
                    PlaceholderView(screen: state.view)
                }
                if let palette = state.palette { PaletteView(store: store, palette: palette) }
                if let pairing = state.pairing { PairingView(store: store, pairing: pairing) }
            }
        }
        .ignoresSafeArea(.container, edges: .top)
        .environment(\.palette, palette)
        .background(WindowConfigurator(title: store.state?.windowTitle, fullscreen: $fullscreen))
    }
}
