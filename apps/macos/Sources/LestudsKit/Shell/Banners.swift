// The banners under the bar, in header order: API status, error, notice (as the core
// orders them). Each is `Banner` from the kit; Rust says which can be dismissed and
// which carries an action (Undo).
import SwiftUI

/// The banners under the bar, floating over the screen: the board inset, gap 6, 8 clear of
/// the bar above.
struct Banners: View {
    let store: AppStore
    let banners: [BannerState]
    @State private var width: CGFloat = 1280
    var body: some View {
        if !banners.isEmpty {
            VStack(spacing: 6) {
                ForEach(Array(banners.enumerated()), id: \.offset) { _, banner in
                    Banner(
                        tone: banner.tone, text: banner.text,
                        action: BannerStyle.action(banner, store: store),
                        dismiss: BannerStyle.dismiss(banner, store: store))
                    // Floating over the screen: lift it off the content beneath.
                    .background { ShadowStack(elevation: .e2, corner: Radius.sm) }
                    .transition(.move(edge: .top).combined(with: .opacity))
                }
            }
            .padding(.horizontal, BoardTier.forWidth(width).inset)
            .padding(.top, 8)
            .padding(.bottom, 8)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        }
    }
}

/// What a banner's buttons send, kept pure so it is testable.
enum BannerStyle {
    /// The banner's action is Undo: the only action Rust offers.
    static func actionCommand(_ banner: BannerState) -> Command? {
        banner.actionLabel == nil ? nil : .undo
    }

    static func dismissCommand(_ banner: BannerState) -> Command? {
        guard banner.dismissLabel != nil, let kind = banner.kind else { return nil }
        return .dismissBanner(kind)
    }

    @MainActor static func action(_ banner: BannerState, store: AppStore) -> BannerButton? {
        guard let label = banner.actionLabel, let command = actionCommand(banner) else { return nil }
        return BannerButton(label: label) { store.send(command) }
    }

    @MainActor static func dismiss(_ banner: BannerState, store: AppStore) -> BannerButton? {
        guard let label = banner.dismissLabel, let command = dismissCommand(banner) else { return nil }
        return BannerButton(label: label) { store.send(command) }
    }
}
