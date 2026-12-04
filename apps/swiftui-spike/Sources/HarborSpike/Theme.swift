// Harbor tokens, transcribed from crates/lestuds-desktop/src/theme.rs.
// A real port would generate this file from the Rust constants.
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
struct ShadowLayer {
    let y: CGFloat
    let blur: CGFloat
    let spread: CGFloat
    let alpha: Double
}

private func L(_ y: CGFloat, _ blur: CGFloat, _ spread: CGFloat, _ alpha: Double) -> ShadowLayer {
    ShadowLayer(y: y, blur: blur, spread: spread, alpha: alpha)
}

enum Elevation { case e1, e2, e3, ep }
enum Level { case l0, l1, l2, l3 }

struct Palette {
    let dark: Bool
    let ground, card, raised, overlay, inset0, inset1, hairline, hairlineGround: UInt32
    let text, muted, accent, onAccent, star, starText, success, danger: UInt32
    let article, video, paper, book, project: UInt32
    let selected, focusTint, keyOnAccent, keyOnAccentText, disabled: UInt32
    let hoverL1, hoverL0, pressedL1, pressedL0, shadow: UInt32
    let scrimAlpha: Double
    let e1, e2, e3, ep: [ShadowLayer]
    let highlights: [Double]?

    func c(_ hex: UInt32) -> Color { Color(hex: hex) }

    func surface(_ level: Level) -> UInt32 {
        switch level {
        case .l0: ground
        case .l1: card
        case .l2: raised
        case .l3: overlay
        }
    }

    func layers(_ e: Elevation) -> [ShadowLayer] {
        switch e {
        case .e1: e1
        case .e2: e2
        case .e3: e3
        case .ep: ep
        }
    }

    func highlight(_ level: Level) -> Double? {
        guard let h = highlights else { return nil }
        switch level {
        case .l0: return nil
        case .l1: return h[0]
        case .l2: return h[1]
        case .l3: return h[2]
        }
    }

    func hover(_ on: Level) -> UInt32 { on == .l0 ? hoverL0 : hoverL1 }
    func pressed(_ on: Level) -> UInt32 { on == .l0 ? pressedL0 : pressedL1 }

    func medium(_ m: Medium) -> Color {
        switch m {
        case .article: c(article)
        case .paper: c(paper)
        case .video: c(video)
        case .book: c(book)
        case .project: c(project)
        }
    }

    static let light = Palette(
        dark: false,
        ground: 0xF3F6FA, card: 0xFFFFFF, raised: 0xFFFFFF, overlay: 0xFFFFFF,
        inset0: 0xE8EDF4, inset1: 0xEEF2F7, hairline: 0xE3E8EF, hairlineGround: 0xE1E7EF,
        text: 0x14202E, muted: 0x566475, accent: 0x1D5FD1, onAccent: 0xFFFFFF,
        star: 0xB25E00, starText: 0x9A5200, success: 0x1E7B3A, danger: 0xB3261E,
        article: 0x2563B8, video: 0xB4235A, paper: 0x6A3FB5, book: 0x9A5200, project: 0x0F7A5C,
        selected: 0xEBF1FB, focusTint: 0xF6ECE0, keyOnAccent: 0x1A51B1, keyOnAccentText: 0xFFFFFF,
        disabled: 0x8792A0,
        hoverL1: 0xF6F8FB, hoverL0: 0xEBEFF5, pressedL1: 0xEDF1F6, pressedL0: 0xE3E9F1,
        shadow: 0x14202E, scrimAlpha: 0.16,
        e1: [L(1, 2, 0, 0.04), L(2, 8, 0, 0.04)],
        e2: [L(1, 2, 0, 0.04), L(4, 12, -2, 0.05), L(16, 40, -12, 0.10)],
        e3: [L(2, 6, 0, 0.05), L(12, 32, -6, 0.12), L(32, 72, -20, 0.18)],
        ep: [L(1, 2, 0, 0.08), L(2, 6, -1, 0.06)],
        highlights: nil
    )

    static let darkPalette = Palette(
        dark: true,
        ground: 0x0F1722, card: 0x182233, raised: 0x1F2B3F, overlay: 0x26344B,
        inset0: 0x0B121C, inset1: 0x121B29, hairline: 0x222E42, hairlineGround: 0x1A2433,
        text: 0xE8EEF6, muted: 0x9AA8BA, accent: 0x6EA2FF, onAccent: 0x0B1220,
        star: 0xFFB84D, starText: 0xFFB84D, success: 0x6FD58A, danger: 0xFF8A80,
        article: 0x7FB0FF, video: 0xFF8FB8, paper: 0xB9A0FF, book: 0xFFB766, project: 0x5FD8B0,
        selected: 0x263654, focusTint: 0x312E28, keyOnAccent: 0x608EE0, keyOnAccentText: 0x0B1220,
        disabled: 0x5B6778,
        hoverL1: 0x1D283A, hoverL0: 0x151E2B, pressedL1: 0x141D2B, pressedL0: 0x0C131D,
        shadow: 0x000000, scrimAlpha: 0.45,
        e1: [L(1, 2, 0, 0.20), L(2, 8, 0, 0.14)],
        e2: [L(1, 2, 0, 0.22), L(8, 24, -6, 0.30), L(24, 56, -16, 0.36)],
        e3: [L(2, 8, 0, 0.28), L(20, 48, -8, 0.44), L(40, 96, -24, 0.50)],
        ep: [L(1, 2, 0, 0.30), L(2, 6, -1, 0.20)],
        highlights: [0.04, 0.05, 0.06]
    )
}

enum Radius {
    static let xs: CGFloat = 5, sm: CGFloat = 8, md: CGFloat = 10, lg: CGFloat = 12
    static let xl: CGFloat = 16, xl2: CGFloat = 20
}

// MARK: - Type

enum Family { case serif, sans }

struct TypeStyle {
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
        var s = self
        if let size { s.size = size }
        if let line { s.line = line }
        if let weight { s.weight = weight }
        if let italic { s.italic = italic }
        return s
    }
}

enum Ty {
    static let display = TypeStyle(family: .serif, weight: 600, size: 52, line: 56, trackingEm: -0.02)
    static let heading = TypeStyle(family: .serif, weight: 500, size: 40, line: 44, trackingEm: -0.01)
    static let section = TypeStyle(family: .serif, weight: 600, size: 26, line: 32)
    static let title = TypeStyle(family: .serif, weight: 500, size: 20, line: 26)
    static let reader = TypeStyle(family: .serif, weight: 400, size: 21, line: 34)
    static let body = TypeStyle(family: .sans, weight: 400, size: 15, line: 22)
    static let label = TypeStyle(family: .sans, weight: 600, size: 14, line: 20)
    static let meta = TypeStyle(family: .sans, weight: 500, size: 13, line: 18)
    static let caps = TypeStyle(family: .sans, weight: 700, size: 12, line: 16, trackingEm: 0.08)
    static let key = TypeStyle(family: .sans, weight: 600, size: 11, line: 18)
}

extension View {
    /// Apply a Harbor type style: exact face, size, line height and tracking.
    func ty(_ s: TypeStyle) -> some View {
        font(.custom(s.postScriptName, fixedSize: s.size))
            .tracking(s.trackingEm * s.size)
            .lineHeight(.exact(points: s.line))
    }
}

enum Fonts {
    static func register() {
        guard let dir = Bundle.module.url(forResource: "Fonts", withExtension: nil),
              let files = try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        else { return }
        for url in files where url.pathExtension == "ttf" {
            CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
        }
    }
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
