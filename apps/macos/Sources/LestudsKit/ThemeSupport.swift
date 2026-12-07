// Hand-written support for the generated tokens in Theme.swift: the palette type,
// colour helpers, type styles with exact faces, font registration, the palette in
// the environment.
import AppKit
import CoreText
import SwiftUI

extension Color {
    init(hex: UInt32, alpha: Double = 1) {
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
struct ShadowLayer: Sendable {
    let y: CGFloat
    let blur: CGFloat
    let spread: CGFloat
    let alpha: Double
}

enum Elevation: Sendable { case e1, e2, e3, ep }
enum Level: Sendable { case l0, l1, l2, l3 }

/// Every colour role and elevation of one appearance. The values are generated into
/// `Theme.swift`; the field order here is the memberwise-initialiser order they use.
struct Palette: Sendable {
    let isDark: Bool
    let ground, card, raised, overlay, inset0, inset1, hairline, hairlineGround: UInt32
    let text, muted, accent, onAccent, star, starText, success, danger: UInt32
    let selected, focusTint, successTint, lamp, onLamp, boarding, secondary, outline, thumb: UInt32
    let keyOnAccent, keyOnAccentText, disabled: UInt32
    let hoverL1, hoverL0, pressedL1, pressedL0, shadow, scrim: UInt32
    let scrimAlpha: Double
    /// The eight line colours lanes take in order; the index comes from Rust.
    let lanes: [UInt32]
    let e1, e2, e3, ep: [ShadowLayer]
    let highlights: [Double]?

    func color(_ hex: UInt32) -> Color { Color(hex: hex) }

    /// The line colour for a lane's index from Rust (wraps; never nil for a real index).
    func lane(_ index: Int) -> UInt32 { lanes[((index % lanes.count) + lanes.count) % lanes.count] }

    func surface(_ level: Level) -> UInt32 {
        switch level {
        case .l0: ground
        case .l1: card
        case .l2: raised
        case .l3: overlay
        }
    }

    func layers(_ elevation: Elevation) -> [ShadowLayer] {
        switch elevation {
        case .e1: e1
        case .e2: e2
        case .e3: e3
        case .ep: ep
        }
    }

    /// The white inner highlight on a level; dark only, none on L0.
    func highlight(_ level: Level) -> Double? {
        guard let highlights else { return nil }
        switch level {
        case .l0: return nil
        case .l1: return highlights[0]
        case .l2: return highlights[1]
        case .l3: return highlights[2]
        }
    }

    func hover(_ on: Level) -> UInt32 { on == .l0 ? hoverL0 : hoverL1 }
    func pressed(_ on: Level) -> UInt32 { on == .l0 ? pressedL0 : pressedL1 }
}

// MARK: - Type

enum Family: Sendable { case serif, sans }

struct TypeStyle: Sendable {
    var family: Family
    var weight: Int
    var size: CGFloat
    var line: CGFloat
    var trackingEm: CGFloat = 0
    var italic = false

    /// Exact PostScript faces, so weight never falls back to synthesis.
    var postScriptName: String {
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

    func with(size: CGFloat? = nil, line: CGFloat? = nil, weight: Int? = nil, italic: Bool? = nil) -> TypeStyle {
        var style = self
        if let size { style.size = size }
        if let line { style.line = line }
        if let weight { style.weight = weight }
        if let italic { style.italic = italic }
        return style
    }
}

extension View {
    /// Apply a Harbor type style: exact face, size, line height and tracking.
    func ty(_ style: TypeStyle) -> some View {
        font(.custom(style.postScriptName, fixedSize: style.size))
            .tracking(style.trackingEm * style.size)
            .lineHeight(.exact(points: style.line))
    }
}

enum Fonts {
    private static let registered: Int = {
        guard let dir = Bundle.module.url(forResource: "Fonts", withExtension: nil),
            let files = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        else { return 0 }
        return files.filter { $0.pathExtension == "ttf" }.reduce(0) { count, url in
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil) ? count + 1 : count
        }
    }()

    /// Register the bundled faces for this process; returns how many registered (9).
    /// Idempotent: later calls return the first call's count.
    @discardableResult
    static func register() -> Int { registered }
}

// MARK: - Palette in the environment

private struct PaletteKey: EnvironmentKey {
    static let defaultValue = Palette.light
}

extension EnvironmentValues {
    var palette: Palette {
        get { self[PaletteKey.self] }
        set { self[PaletteKey.self] = newValue }
    }
}

extension Chrome {
    /// The smallest content size the window may take (hand-set; not a generated token).
    static let minWindowWidth: CGFloat = 640
    static let minWindowHeight: CGFloat = 480
    /// Below this content height the Bench uses its compact layout.
    static let benchCompactHeight: CGFloat = 600
    /// Below this height the shortcut sheet's list scrolls as one column.
    static let shortcutsSingleColumnHeight: CGFloat = 460

    /// The bar's leading inset: it clears the traffic lights windowed, collapses in full screen.
    static func leadingInset(fullscreen: Bool) -> CGFloat {
        fullscreen ? fullscreenInset : windowedInset
    }
}
