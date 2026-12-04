// The banners under the bar, in header order: API status, error, notice (as the core
// orders them). Each is `Banner` from the kit.
import SwiftUI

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
