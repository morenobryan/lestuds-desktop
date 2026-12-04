// Every screen is a placeholder until its task lands (8-14).
import SwiftUI

struct PlaceholderView: View {
    let screen: Screen
    @Environment(\.palette) private var p

    var body: some View {
        Text(screen.rawValue.capitalized)
            .ty(Ty.section)
            .foregroundStyle(Color(hex: p.muted))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier("screen-\(screen.rawValue)")
    }
}
