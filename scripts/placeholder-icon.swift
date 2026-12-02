// Placeholder app icon (1024x1024 PNG), drawn with CoreGraphics.
// Usage: swift scripts/placeholder-icon.swift <stable|dev> <out.png>
// Stable: Harbor blue ground with an amber dot. Dev: graphite ground with yellow stripes.
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let args = CommandLine.arguments
guard args.count == 3, args[1] == "stable" || args[1] == "dev" else {
    FileHandle.standardError.write(Data("usage: placeholder-icon.swift <stable|dev> <out.png>\n".utf8))
    exit(2)
}
let dev = args[1] == "dev"
let side = 1024
let space = CGColorSpaceCreateDeviceRGB()
guard let ctx = CGContext(
    data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0,
    space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
) else { exit(1) }

func color(_ hex: UInt32) -> CGColor {
    CGColor(
        red: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
        blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
}

// macOS icon grid: an 824-point rounded square centred in the canvas.
let inset: CGFloat = 100
let rect = CGRect(x: inset, y: inset, width: CGFloat(side) - 2 * inset, height: CGFloat(side) - 2 * inset)
let shape = CGPath(roundedRect: rect, cornerWidth: 185, cornerHeight: 185, transform: nil)
ctx.addPath(shape)
ctx.clip()
ctx.setFillColor(color(dev ? 0x2B2D31 : 0x2E5AAC))
ctx.fill(rect)

if dev {
    ctx.setStrokeColor(color(0xF2C21B))
    ctx.setLineWidth(70)
    var x: CGFloat = -600
    while x < 1700 {
        ctx.move(to: CGPoint(x: x, y: 0))
        ctx.addLine(to: CGPoint(x: x + 1024, y: 1024))
        x += 190
    }
    ctx.strokePath()
} else {
    ctx.setFillColor(color(0xE0A526))
    ctx.fillEllipse(in: CGRect(x: 512 - 150, y: 512 - 150, width: 300, height: 300))
}

guard let image = ctx.makeImage(),
    let dest = CGImageDestinationCreateWithURL(
        URL(fileURLWithPath: args[2]) as CFURL, UTType.png.identifier as CFString, 1, nil)
else { exit(1) }
CGImageDestinationAddImage(dest, image, nil)
exit(CGImageDestinationFinalize(dest) ? 0 : 1)
