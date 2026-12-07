// Renders the Chrome extension toolbar icons from the dark app icon: crops the
// 1024 px render to its squircle and masks everything outside the squircle to
// transparent. Quick Look renders the SVG over opaque white, so without the
// mask the corners show as white squares on a dark toolbar.
// Usage: swift scripts/extension-icons.swift <lestuds-dark.png> <out-dir>
import AppKit
import CoreGraphics

let args = CommandLine.arguments
guard args.count == 3,
      let source = NSImage(contentsOfFile: args[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil)
else { fatalError("usage: extension-icons.swift <lestuds-dark.png> <out-dir>") }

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

let crop = source.cropping(to: CGRect(x: 100, y: 100, width: 824, height: 824))!
for size in [16, 32, 48, 128] {
    let n = CGFloat(size)
    let ctx = CGContext(
        data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.interpolationQuality = .high
    // CoreGraphics is y-up; the squircle is symmetric, so no flip is needed for the mask.
    ctx.addPath(squircle(scale: n / 824))
    ctx.clip()
    ctx.draw(crop, in: CGRect(x: 0, y: 0, width: n, height: n))
    let out = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    try! out.representation(using: .png, properties: [:])!
        .write(to: URL(fileURLWithPath: "\(args[2])/icon-\(size).png"))
}
print("rendered extension icons")
