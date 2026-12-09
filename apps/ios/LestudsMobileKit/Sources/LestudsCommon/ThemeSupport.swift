// Hand-written support for the generated tokens in Theme.swift: the palette type, colour
// helpers, type styles with exact faces that scale with Dynamic Type, font registration and
// the palette in the environment. The Mac app has the same file with fixed sizes.
import CoreText
import SwiftUI
import UIKit

extension Color {
    public init(hex: UInt32, alpha: Double = 1) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255,
            opacity: alpha
        )
    }
}

/// One shadow layer: offset-y, CSS-style blur, spread, alpha. Offset-x is always 0.
public struct ShadowLayer: Sendable {
    public let y: CGFloat
    public let blur: CGFloat
    public let spread: CGFloat
    public let alpha: Double
}

/// Every colour role and elevation of one appearance. The values are generated into
/// `Theme.swift`; the field order here is the memberwise-initialiser order they use.
public struct Palette: Sendable {
    public let isDark: Bool
    public let ground, card, raised, overlay, inset0, inset1, hairline, hairlineGround: UInt32
    public let text, muted, accent, onAccent, star, starText, success, danger: UInt32
    public let selected, focusTint, successTint, lamp, onLamp, boarding, secondary, outline, thumb: UInt32
    public let keyOnAccent, keyOnAccentText, disabled: UInt32
    public let hoverL1, hoverL0, pressedL1, pressedL0, shadow, scrim: UInt32
    public let scrimAlpha: Double
    /// The eight line colours lanes take in order; the index comes from Rust.
    public let lanes: [UInt32]
    public let e1, e2, e3, ep: [ShadowLayer]
    public let highlights: [Double]?

    public func color(_ hex: UInt32) -> Color { Color(hex: hex) }

    /// The line colour for a lane's index from Rust (wraps; never nil for a real index).
    public func lane(_ index: Int) -> UInt32 { lanes[((index % lanes.count) + lanes.count) % lanes.count] }

    /// A lane's colour, or the muted ink for an unfiled item.
    public func laneColor(_ index: Int?) -> Color {
        index.map { Color(hex: lane($0)) } ?? Color(hex: muted)
    }

    /// The palette for a colour scheme.
    public static func resolved(for scheme: ColorScheme) -> Self { scheme == .dark ? .dark : .light }
}

// MARK: - Type

public enum Family: Sendable { case serif, sans }

public struct TypeStyle: Sendable {
    public var family: Family
    public var weight: Int
    public var size: CGFloat
    public var line: CGFloat
    public var trackingEm: CGFloat = 0
    public var italic = false

    /// Exact PostScript faces, so weight never falls back to synthesis.
    public var postScriptName: String {
        switch (family, weight, italic) {
        case (.serif, _, true): weight >= 500 ? "NewsreaderItalic-MediumItalic" : "NewsreaderItalic-Italic"
        case (.serif, ...400, false): "NewsreaderRoman-Regular"
        case (.serif, 401...500, false): "NewsreaderRoman-Medium"
        case (.serif, _, false): "NewsreaderRoman-SemiBold"
        case (.sans, ...400, _): "InstrumentSans-Regular"
        case (.sans, 401...500, _): "InstrumentSans-Medium"
        case (.sans, 501...600, _): "InstrumentSans-SemiBold"
        case (.sans, _, _): "InstrumentSans-Bold"
        }
    }

    public func with(size: CGFloat? = nil, line: CGFloat? = nil, weight: Int? = nil, italic: Bool? = nil) -> Self {
        var style = self
        if let size { style.size = size }
        if let line { style.line = line }
        if let weight { style.weight = weight }
        if let italic { style.italic = italic }
        return style
    }

    /// The face at this style's size, scaled with Dynamic Type relative to `textStyle`.
    public func font(relativeTo textStyle: Font.TextStyle = .body) -> Font {
        .custom(postScriptName, size: size, relativeTo: textStyle)
    }
}

extension View {
    /// Apply a Harbor type style: exact face, size and tracking, scaling with Dynamic Type
    /// relative to `textStyle` (the iOS style closest to this one's role).
    public func ty(_ style: TypeStyle, relativeTo textStyle: Font.TextStyle = .body) -> some View {
        font(style.font(relativeTo: textStyle))
            .tracking(style.trackingEm * style.size)
    }
}

extension Font {
    /// The reader's body face (Newsreader) at exactly `points`; the caller scales for Dynamic Type.
    public static func reader(points: CGFloat, bold: Bool = false, italic: Bool = false) -> Font {
        let face = switch (italic, bold) {
        case (true, true): "NewsreaderItalic-MediumItalic"
        case (true, false): "NewsreaderItalic-Italic"
        case (false, true): "NewsreaderRoman-SemiBold"
        case (false, false): "NewsreaderRoman-Regular"
        }
        return .custom(face, fixedSize: points)
    }
}

public enum Fonts {
    private static let registered: Int = {
        guard let dir = Bundle.module.url(forResource: "Fonts", withExtension: nil),
            let files = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        else { return 0 }
        return files.filter { $0.pathExtension == "ttf" }.reduce(0) { count, url in
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil) ? count + 1 : count
        }
    }()

    /// Register the bundled faces for this process (the app and the widget each call it);
    /// returns how many registered (9). Idempotent: later calls return the first call's count.
    @discardableResult
    public static func register() -> Int { registered }

    /// The natural line height of a face at a size, for exact reader leading.
    public static func lineHeight(postScriptName: String, size: CGFloat) -> CGFloat {
        UIFont(name: postScriptName, size: size)?.lineHeight ?? size * 1.3
    }
}

// MARK: - Palette in the environment

private struct PaletteKey: EnvironmentKey {
    static let defaultValue = Palette.light
}

extension EnvironmentValues {
    public var palette: Palette {
        get { self[PaletteKey.self] }
        set { self[PaletteKey.self] = newValue }
    }
}

/// Puts the palette for the current colour scheme in the environment, tints controls with the
/// ink accent and paints the ground. Apply once to a screen's root, and to every sheet's root.
public struct LestudsTheme: ViewModifier {
    @Environment(\.colorScheme) private var scheme

    public init() {}

    public func body(content: Content) -> some View {
        let palette = Palette.resolved(for: scheme)
        content
            .environment(\.palette, palette)
            .tint(Color(hex: palette.accent))
            .foregroundStyle(Color(hex: palette.text))
    }
}

extension View {
    public func lestudsTheme() -> some View { modifier(LestudsTheme()) }
}
