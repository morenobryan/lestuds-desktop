// The icon for each kind, drawn from the Tabler outline set the Mac app uses. The bundled SVGs
// are parsed once into vector paths and stroked, so they tint with the foreground style.
import SwiftUI

public enum KindIcons {
    /// The strokes of a kind's icon in the SVG's 24 by 24 box; empty when the file is missing.
    public static func paths(_ medium: Medium) -> [Path] {
        cache.paths(for: medium)
    }

    private static let cache = Cache()

    private final class Cache: @unchecked Sendable {
        private let lock = NSLock()
        private var store: [Medium: [Path]] = [:]

        func paths(for medium: Medium) -> [Path] {
            lock.lock()
            defer { lock.unlock() }
            if let hit = store[medium] { return hit }
            let loaded: [Path]
            if let url = Bundle.module.url(forResource: medium.tablerIcon, withExtension: "svg", subdirectory: "Icons"),
                let text = try? String(contentsOf: url, encoding: .utf8)
            {
                loaded = SVGPath.paths(inSVG: text)
            } else {
                loaded = []
            }
            store[medium] = loaded
            return loaded
        }
    }
}

/// A kind's icon, tinted by the caller's foreground style. Decorative: the caller names it for
/// VoiceOver. A missing icon keeps its box so rows stay aligned.
public struct KindIcon: View {
    let medium: Medium
    @ScaledMetric private var size: CGFloat

    public init(_ medium: Medium, size: CGFloat = 20) {
        self.medium = medium
        _size = ScaledMetric(wrappedValue: size, relativeTo: .body)
    }

    public var body: some View {
        let paths = KindIcons.paths(medium)
        Canvas { context, canvas in
            let scale = canvas.width / 24
            let style = StrokeStyle(lineWidth: 2 * scale, lineCap: .round, lineJoin: .round)
            for path in paths {
                let scaled = path.applying(CGAffineTransform(scaleX: scale, y: scale))
                context.stroke(scaled, with: .foreground, style: style)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
