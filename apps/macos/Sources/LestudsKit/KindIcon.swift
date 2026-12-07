// The icon for each kind, drawn from the Tabler outline set Tally also uses.
// Resources/Icons holds only the SVGs lestuds needs (see its VERSION and LICENSE).

import AppKit
import SwiftUI

extension Medium {
    /// The Tabler icon name for this kind.
    var tablerIcon: String {
        switch self {
        case .article: "article"
        case .paper: "file-text"
        case .video: "player-play"
        case .book: "book"
        case .project: "code"
        case .course: "school"
        case .podcast: "headphones"
        }
    }
}

/// Loads and caches the bundled kind icons as template images, so SwiftUI tints them with
/// `foregroundStyle` and NSImage keeps them as vectors at any size.
@MainActor
enum KindIcons {
    private static var cache: [Medium: NSImage] = [:]

    static func image(_ medium: Medium) -> NSImage? {
        if let cached = cache[medium] { return cached }
        guard let url = Bundle.module.url(
            forResource: medium.tablerIcon, withExtension: "svg", subdirectory: "Icons"
        ), let image = NSImage(contentsOf: url) else { return nil }
        image.isTemplate = true
        cache[medium] = image
        return image
    }
}

/// A kind's icon, tinted by the caller's foreground style. Decorative: the caller names it
/// for VoiceOver. A missing icon keeps its box so rows stay aligned.
struct KindIcon: View {
    let medium: Medium
    var size: CGFloat = 16

    var body: some View {
        if let image = KindIcons.image(medium) {
            Image(nsImage: image)
                .renderingMode(.template)
                .resizable()
                .interpolation(.high)
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        } else {
            Color.clear.frame(width: size, height: size)
        }
    }
}

/// A list row's Kind cell: the icon, its name in a 200 ms tooltip and for VoiceOver.
struct KindCellIcon: View {
    let medium: Medium
    let label: String

    var body: some View {
        KindIcon(medium: medium, size: 16)
            .contentShape(Rectangle())
            .tooltip(label)
            .accessibilityElement()
            .accessibilityLabel(label)
    }
}
