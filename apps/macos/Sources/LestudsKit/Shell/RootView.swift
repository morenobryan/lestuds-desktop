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
                    screen(state)
                        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                        // Banners float over the screen, so it never shifts as they come and go.
                        .overlay(alignment: .top) {
                            Banners(store: store, banners: state.banners)
                                .animation(.easeOut(duration: 0.18), value: state.banners)
                        }
                }
                if let palette = state.palette { PaletteView(store: store, palette: palette) }
                if let add = state.add { AddSheetView(store: store, sheet: add) }
                if let estimate = state.estimate { EstimateSheetView(store: store, sheet: estimate) }
                if let sheet = state.shortcuts { ShortcutsView(store: store, sheet: sheet) }
                if let pairing = state.pairing { PairingView(store: store, pairing: pairing) }
            }
        }
        .overlayPreferenceValue(TooltipKey.self) { request in TooltipLayer(request: request) }
        .ignoresSafeArea(.container, edges: .top)
        .environment(\.palette, palette)
        .background(WindowConfigurator(title: store.state?.windowTitle, fullscreen: $fullscreen))
    }

    @ViewBuilder private func screen(_ state: ViewState) -> some View {
        switch state.view {
        case .bench:
            if let bench = state.bench { BenchView(store: store, bench: bench) }
        case .inbox:
            if let inbox = state.inbox { InboxView(store: store, state: inbox) }
        case .library:
            if let library = state.library { LibraryView(store: store, state: library) }
        case .reader:
            ReaderView(store: store, reader: state.reader, emptyMessage: state.readerEmpty)
        case .detail:
            DetailScreen(store: store, detail: state.detail)
        case .review:
            if let review = state.review { ReviewView(store: store, review: review) }
        case .settings:
            if let settings = state.settings { SettingsView(store: store, state: settings) }
        }
    }
}
