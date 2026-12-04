import SwiftUI

struct RootView: View {
    let store: AppStore
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let palette = scheme == .dark ? Palette.dark : Palette.light
        ZStack {
            Color(hex: palette.ground)
            if let state = store.state {
                VStack(spacing: 0) {
                    TitleBar(store: store, state: state)
                    Banners(banners: state.banners)
                    // The capture strip (Bench and Inbox) lands with Task 8.
                    PlaceholderView(screen: state.view)
                }
                // Overlay slots: the palette (Task 12) and the pairing prompt (Task 14).
            }
        }
        .ignoresSafeArea(.container, edges: .top)
        .environment(\.palette, palette)
        .background(WindowConfigurator(title: store.state?.windowTitle))
    }
}
