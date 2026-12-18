// Draws the iPhone app icon: the ink "L" in Newsreader on the paper ground, with the amber
// departure-board lamp. Writes light, dark and tinted 1024 px PNGs into the asset catalog.
//
//   swift scripts/make-ios-icon.swift
import AppKit
import CoreText

let root = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent().deletingLastPathComponent()
let fonts = root.appending(path: "apps/ios/LestudsMobileKit/Sources/LestudsCommon/Resources/Fonts")
let output = root.appending(path: "apps/ios/App/Assets.xcassets/AppIcon.appiconset")
CTFontManagerRegisterFontsForURL(fonts.appending(path: "Newsreader-600.ttf") as CFURL, .process, nil)

func colour(_ hex: UInt32) -> CGColor {
    CGColor(
        srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
        blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
}

struct Variant {
    let name: String
    let ground: UInt32
    let ink: UInt32
    let lamp: UInt32
}

let variants = [
    Variant(name: "icon-light", ground: 0xF5F3EE, ink: 0x111214, lamp: 0xC98A00),
    Variant(name: "icon-dark", ground: 0x111214, ink: 0xF4F4F2, lamp: 0xF2A900),
    // Tinted icons are grayscale: the system colours them.
    Variant(name: "icon-tinted", ground: 0x000000, ink: 0xFFFFFF, lamp: 0x9A9A9A),
]

func render(_ variant: Variant) throws {
    let size = 1024
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    let context = CGContext(
        data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0, space: space,
        bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    context.setFillColor(colour(variant.ground))
    context.fill(CGRect(x: 0, y: 0, width: size, height: size))

    // A thin hairline rule near the foot, like the board's table rule.
    context.setFillColor(colour(variant.ink).copy(alpha: 0.16)!)
    context.fill(CGRect(x: 168, y: 236, width: 688, height: 6))

    // The L, set in Newsreader SemiBold and centred on its own bounds.
    let font = CTFontCreateWithName("NewsreaderRoman-SemiBold" as CFString, 760, nil)
    let attributes: [NSAttributedString.Key: Any] = [
        .font: font, .foregroundColor: colour(variant.ink),
    ]
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: "L", attributes: attributes))
    let bounds = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds)
    context.textPosition = CGPoint(x: 512 - bounds.midX - 10, y: 512 - bounds.midY + 20)
    CTLineDraw(line, context)

    // The lamp: a square amber strip, the board's "now" marker, to the right of the L's foot.
    context.setFillColor(colour(variant.lamp))
    let lamp = CGRect(x: 640, y: 560, width: 170, height: 170)
    context.addPath(CGPath(roundedRect: lamp, cornerWidth: 28, cornerHeight: 28, transform: nil))
    context.fillPath()

    let image = context.makeImage()!
    let rep = NSBitmapImageRep(cgImage: image)
    let data = rep.representation(using: .png, properties: [:])!
    try data.write(to: output.appending(path: "\(variant.name).png"))
}

for variant in variants { try render(variant) }

let contents = """
{
  "images" : [
    { "filename" : "icon-light.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" },
    { "appearances" : [ { "appearance" : "luminosity", "value" : "dark" } ], "filename" : "icon-dark.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" },
    { "appearances" : [ { "appearance" : "luminosity", "value" : "tinted" } ], "filename" : "icon-tinted.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" }
  ],
  "info" : { "author" : "xcode", "version" : 1 }
}

"""
try contents.write(to: output.appending(path: "Contents.json"), atomically: true, encoding: .utf8)
print("wrote \(variants.count) icons to \(output.path)")
