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
                    // Rust gates the capture strip to Bench and Inbox.
                    if let capture = state.capture { CaptureStripView(store: store, strip: capture) }
                    switch state.view {
                    case .bench:
                        if let bench = state.bench { BenchView(store: store, bench: bench) }
                    case .inbox:
                        if let inbox = state.inbox { InboxView(store: store, state: inbox) }
                    default:
                        PlaceholderView(screen: state.view)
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
