// Renders the Chrome extension toolbar icons (and the popup logo) from the dark
// app icon SVG, drawn straight onto a transparent canvas and clipped to its
// squircle. The Quick Look PNG is not used: it is rendered over opaque white,
// which leaves white corners and a light rim at the squircle edge.
// Usage: swift scripts/extension-icons.swift <lestuds-dark.svg> <out-dir>
import AppKit
import CoreGraphics

let args = CommandLine.arguments
guard args.count == 3, let source = NSImage(contentsOfFile: args[1])
else { fatalError("usage: extension-icons.swift <lestuds-dark.svg> <out-dir>") }

// The squircle from lestuds-dark.svg (1024 canvas, 100 px margin), shifted to the crop origin.
func squircle(scale s: CGFloat) -> CGPath {
    let p = CGMutablePath()
    func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: (x - 100) * s, y: (y - 100) * s) }
    p.move(to: pt(640.6, 100))
    p.addCurve(to: pt(806.9, 113.9), control1: pt(722.2, 100), control2: pt(763, 100))
    p.addCurve(to: pt(910.1, 217.1), control1: pt(854.9, 131.3), control2: pt(892.7, 169.1))
    p.addCurve(to: pt(924, 383.4), control1: pt(924, 261), control2: pt(924, 301.8))
    p.addLine(to: pt(924, 640.6))
    p.addCurve(to: pt(910.1, 806.9), control1: pt(924, 722.2), control2: pt(924, 763))
    p.addCurve(to: pt(806.9, 910.1), control1: pt(892.7, 854.9), control2: pt(854.9, 892.7))
    p.addCurve(to: pt(640.6, 924), control1: pt(763, 924), control2: pt(722.2, 924))
    p.addLine(to: pt(383.4, 924))
    p.addCurve(to: pt(217.1, 910.1), control1: pt(301.8, 924), control2: pt(261, 924))
    p.addCurve(to: pt(113.9, 806.9), control1: pt(169.1, 892.7), control2: pt(131.3, 854.9))
    p.addCurve(to: pt(100, 640.6), control1: pt(100, 763), control2: pt(100, 722.2))
    p.addLine(to: pt(100, 383.4))
    p.addCurve(to: pt(113.9, 217.1), control1: pt(100, 301.8), control2: pt(100, 261))
    p.addCurve(to: pt(217.1, 113.9), control1: pt(131.3, 169.1), control2: pt(169.1, 131.3))
    p.addCurve(to: pt(383.4, 100), control1: pt(261, 100), control2: pt(301.8, 100))
    p.closeSubpath()
    return p
}

for size in [16, 32, 48, 64, 128] {
    let n = CGFloat(size)
    let ctx = CGContext(
        data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.interpolationQuality = .high
    // Clip a hair inside the squircle so no edge pixel blends with anything outside it.
    let inset: CGFloat = 0.25
    ctx.saveGState()
    ctx.translateBy(x: inset, y: inset)
    ctx.addPath(squircle(scale: (n - 2 * inset) / 824))
    ctx.restoreGState()
    ctx.clip()
    // The SVG's 1024 canvas has 100 px of margin per side: draw it so the squircle fills the icon.
    let scale = n / 824
    let full = CGRect(x: -100 * scale, y: -100 * scale, width: 1024 * scale, height: 1024 * scale)
    let ns = NSGraphicsContext(cgContext: ctx, flipped: false)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = ns
    source.draw(in: full, from: .zero, operation: .sourceOver, fraction: 1)
    NSGraphicsContext.restoreGraphicsState()
    let out = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    try! out.representation(using: .png, properties: [:])!
        .write(to: URL(fileURLWithPath: "\(args[2])/icon-\(size).png"))
}
print("rendered extension icons")
