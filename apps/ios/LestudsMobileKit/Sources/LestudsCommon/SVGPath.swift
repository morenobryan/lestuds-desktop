import CoreGraphics
import Foundation
import SwiftUI

/// A parser for the subset of SVG path data the Tabler outline icons use
/// (`M m L l H h V v C c S s A a Z z`), so the bundled SVGs stay the single source of the icons
/// and draw as vectors at any size.
public enum SVGPath {
    /// The path of every `<path d="…">` in an SVG file, except a `stroke="none"` frame.
    public static func paths(inSVG svg: String) -> [Path] {
        var out: [Path] = []
        var rest = Substring(svg)
        while let start = rest.range(of: "<path") {
            rest = rest[start.upperBound...]
            guard let end = rest.range(of: "/>") else { break }
            let tag = rest[..<end.lowerBound]
            rest = rest[end.upperBound...]
            if tag.contains("stroke=\"none\"") { continue }
            guard let d = attribute("d", in: tag) else { continue }
            out.append(path(d))
        }
        return out
    }

    private static func attribute(_ name: String, in tag: Substring) -> String? {
        guard let open = tag.range(of: "\(name)=\"") else { return nil }
        let value = tag[open.upperBound...]
        guard let close = value.firstIndex(of: "\"") else { return nil }
        return String(value[..<close])
    }

    /// One path from its `d` attribute.
    public static func path(_ d: String) -> Path {
        var scanner = Scanner(d)
        var path = Path()
        var current = CGPoint.zero
        var start = CGPoint.zero
        var lastCubic: CGPoint?
        var command: Character = "M"
        while let next = scanner.nextCommand() {
            command = next ?? command
            let relative = command.isLowercase
            let base: (CGPoint) -> CGPoint = { relative ? CGPoint(x: current.x + $0.x, y: current.y + $0.y) : $0 }
            var cubic: CGPoint?
            switch command {
            case "M", "m":
                guard let p = scanner.point() else { return path }
                current = base(p)
                start = current
                path.move(to: current)
                command = relative ? "l" : "L"
            case "L", "l":
                guard let p = scanner.point() else { return path }
                current = base(p)
                path.addLine(to: current)
            case "H", "h":
                guard let x = scanner.number() else { return path }
                current.x = relative ? current.x + x : x
                path.addLine(to: current)
            case "V", "v":
                guard let y = scanner.number() else { return path }
                current.y = relative ? current.y + y : y
                path.addLine(to: current)
            case "C", "c":
                guard let a = scanner.point(), let b = scanner.point(), let e = scanner.point() else { return path }
                let c1 = base(a), c2 = base(b), end = base(e)
                path.addCurve(to: end, control1: c1, control2: c2)
                cubic = c2
                current = end
            case "S", "s":
                guard let b = scanner.point(), let e = scanner.point() else { return path }
                let c1 = lastCubic.map { CGPoint(x: 2 * current.x - $0.x, y: 2 * current.y - $0.y) } ?? current
                let c2 = base(b), end = base(e)
                path.addCurve(to: end, control1: c1, control2: c2)
                cubic = c2
                current = end
            case "A", "a":
                guard let rx = scanner.number(), let ry = scanner.number(), let rot = scanner.number(),
                    let large = scanner.flag(), let sweep = scanner.flag(), let e = scanner.point()
                else { return path }
                let end = base(e)
                addArc(&path, from: current, to: end, rx: rx, ry: ry, rotation: rot, large: large, sweep: sweep)
                current = end
            case "Z", "z":
                path.closeSubpath()
                current = start
            default:
                return path
            }
            lastCubic = cubic
        }
        return path
    }

    /// SVG's endpoint arc, as cubic curves (F.6 of the SVG spec).
    private static func addArc(
        _ path: inout Path, from p0: CGPoint, to p1: CGPoint, rx rxIn: CGFloat, ry ryIn: CGFloat,
        rotation: CGFloat, large: Bool, sweep: Bool
    ) {
        guard p0 != p1 else { return }
        var rx = abs(rxIn), ry = abs(ryIn)
        guard rx > 0, ry > 0 else { path.addLine(to: p1); return }
        let phi = rotation * .pi / 180
        let cosPhi = cos(phi), sinPhi = sin(phi)
        let dx = (p0.x - p1.x) / 2, dy = (p0.y - p1.y) / 2
        let x1 = cosPhi * dx + sinPhi * dy
        let y1 = -sinPhi * dx + cosPhi * dy
        let lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry)
        if lambda > 1 { rx *= lambda.squareRoot(); ry *= lambda.squareRoot() }
        let numerator = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1
        let denominator = rx * rx * y1 * y1 + ry * ry * x1 * x1
        var factor = denominator == 0 ? 0 : max(0, numerator / denominator).squareRoot()
        if large == sweep { factor = -factor }
        let cxp = factor * rx * y1 / ry
        let cyp = -factor * ry * x1 / rx
        let cx = cosPhi * cxp - sinPhi * cyp + (p0.x + p1.x) / 2
        let cy = sinPhi * cxp + cosPhi * cyp + (p0.y + p1.y) / 2
        func angle(_ ux: CGFloat, _ uy: CGFloat, _ vx: CGFloat, _ vy: CGFloat) -> CGFloat {
            let dot = ux * vx + uy * vy
            let len = (ux * ux + uy * uy).squareRoot() * (vx * vx + vy * vy).squareRoot()
            var a = acos(max(-1, min(1, dot / len)))
            if ux * vy - uy * vx < 0 { a = -a }
            return a
        }
        let theta1 = angle(1, 0, (x1 - cxp) / rx, (y1 - cyp) / ry)
        var delta = angle((x1 - cxp) / rx, (y1 - cyp) / ry, (-x1 - cxp) / rx, (-y1 - cyp) / ry)
        if !sweep && delta > 0 { delta -= 2 * .pi }
        if sweep && delta < 0 { delta += 2 * .pi }
        let segments = max(1, Int((abs(delta) / (.pi / 2)).rounded(.up)))
        let step = delta / CGFloat(segments)
        let k = 4 / 3 * tan(step / 4)
        var t = theta1
        for _ in 0..<segments {
            let c1 = cos(t), s1 = sin(t), c2 = cos(t + step), s2 = sin(t + step)
            func map(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                CGPoint(x: cosPhi * rx * x - sinPhi * ry * y + cx, y: sinPhi * rx * x + cosPhi * ry * y + cy)
            }
            path.addCurve(
                to: map(c2, s2),
                control1: map(c1 - k * s1, s1 + k * c1),
                control2: map(c2 + k * s2, s2 - k * c2))
            t += step
        }
    }

    /// A tiny tokenizer over path data.
    private struct Scanner {
        private let chars: [Character]
        private var index = 0

        init(_ text: String) { chars = Array(text) }

        private mutating func skipSeparators() {
            while index < chars.count, chars[index] == " " || chars[index] == "," || chars[index] == "\n" { index += 1 }
        }

        /// The next command letter, `.some(nil)` when numbers continue the previous command,
        /// or nil at the end.
        mutating func nextCommand() -> Character?? {
            skipSeparators()
            guard index < chars.count else { return nil }
            if chars[index].isLetter {
                defer { index += 1 }
                return .some(chars[index])
            }
            return .some(nil)
        }

        mutating func number() -> CGFloat? {
            skipSeparators()
            var text = ""
            var seenDot = false
            while index < chars.count {
                let c = chars[index]
                if c == "-" || c == "+" {
                    if !text.isEmpty { break }
                } else if c == "." {
                    if seenDot { break }
                    seenDot = true
                } else if !c.isNumber {
                    break
                }
                text.append(c)
                index += 1
            }
            return Double(text).map { CGFloat($0) }
        }

        mutating func flag() -> Bool? {
            skipSeparators()
            guard index < chars.count, chars[index] == "0" || chars[index] == "1" else { return nil }
            defer { index += 1 }
            return chars[index] == "1"
        }

        mutating func point() -> CGPoint? {
            guard let x = number(), let y = number() else { return nil }
            return CGPoint(x: x, y: y)
        }
    }
}
