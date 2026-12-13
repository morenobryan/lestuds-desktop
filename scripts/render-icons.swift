import AppKit

// The legacy macOS icon outline at 824 points.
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

func render(_ size: Int, margin: CGFloat, layers: [NSImage], destination: String) throws {
    let ctx = CGContext(
        data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    let side = CGFloat(size) - margin * 2
    ctx.translateBy(x: margin, y: margin)
    ctx.addPath(squircle(scale: side / 824))
    ctx.clip()
    ctx.interpolationQuality = .high
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
    let square = CGRect(x: 0, y: 0, width: side, height: side)
    for layer in layers {
        layer.draw(in: square, from: .zero, operation: .sourceOver, fraction: 1)
    }
    NSGraphicsContext.restoreGraphicsState()
    let out = NSBitmapImageRep(cgImage: ctx.makeImage()!)
    try out.representation(using: .png, properties: [:])!
        .write(to: URL(fileURLWithPath: destination), options: .atomic)
}

let dir = "crates/lestuds-desktop/assets/icon"
let lamp = NSImage(contentsOfFile: "\(dir)/Lestuds.icon/Assets/lamp.png")!
let tape = NSImage(contentsOfFile: "\(dir)/LestudsDev.icon/Assets/tape.svg")!
try render(1024, margin: 100, layers: [lamp], destination: "\(dir)/lestuds-stable.png")
try render(1024, margin: 100, layers: [lamp, tape], destination: "\(dir)/lestuds-dev.png")
for size in [16, 32, 48, 64, 128] {
    try render(size, margin: 0, layers: [lamp], destination: "extension/icons/icon-\(size).png")
}
