// Draws the Unseal mark (an opened ring around a keyhole) and writes every icon the app uses.
// Run from anywhere: swift packaging/icon/make-icons.swift. The results are committed.
import AppKit

let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent()

func rgb(_ hex: Int) -> CGColor {
    CGColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: 1)
}
func gradient(_ a: CGColor, _ b: CGColor) -> CGGradient {
    CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: [a, b] as CFArray, locations: nil)!
}

/// The mark in a unit square centred at the origin; the ring's outer diameter is 1.
enum Mark {
    static let line: CGFloat = 0.115
    static func ring() -> CGPath {
        let r = 0.5 - line / 2
        // y goes up: the opening is at the upper right
        let arc = CGMutablePath()
        arc.addArc(center: .zero, radius: r, startAngle: 15 * .pi / 180, endAngle: 75 * .pi / 180, clockwise: true)
        return arc.copy(strokingWithWidth: line, lineCap: .round, lineJoin: .round, miterLimit: 10)
    }
    static func keyhole() -> CGPath {
        let p = CGMutablePath()
        p.addEllipse(in: CGRect(x: -0.115, y: -0.035, width: 0.23, height: 0.23))
        p.addRoundedRect(in: CGRect(x: -0.052, y: -0.21, width: 0.104, height: 0.28), cornerWidth: 0.052, cornerHeight: 0.052)
        return p
    }
}

enum Background { case none, tile }

func render(_ px: Int, mark: CGFloat, background: Background, ring: (CGColor, CGColor), keyhole: CGColor) -> Data {
    let ctx = CGContext(data: nil, width: px, height: px, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    let s = CGFloat(px)
    ctx.interpolationQuality = .high
    if background != .none {
        ctx.saveGState()
        if background == .tile {
            // macOS grid: an 824 pt tile on a 1024 pt canvas
            let side = s * 824 / 1024, o = (s - side) / 2
            ctx.addPath(CGPath(roundedRect: CGRect(x: o, y: o, width: side, height: side), cornerWidth: side * 0.225, cornerHeight: side * 0.225, transform: nil))
            ctx.clip()
        }
        ctx.drawLinearGradient(gradient(rgb(0x1E1F26), rgb(0x08080A)), start: CGPoint(x: 0, y: s), end: .zero, options: [])
        ctx.restoreGState()
    }
    ctx.translateBy(x: s / 2, y: s / 2)
    ctx.scaleBy(x: s * mark, y: s * mark)
    ctx.saveGState()
    ctx.addPath(Mark.ring()); ctx.clip()
    ctx.drawLinearGradient(gradient(ring.0, ring.1), start: CGPoint(x: 0.35, y: 0.5), end: CGPoint(x: -0.35, y: -0.5), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    ctx.restoreGState()
    // even-odd would punch a hole where the circle meets the slot
    ctx.addPath(Mark.keyhole()); ctx.setFillColor(keyhole); ctx.fillPath(using: .winding)
    return NSBitmapImageRep(cgImage: ctx.makeImage()!).representation(using: .png, properties: [:])!
}

func write(_ data: Data, _ url: URL) throws {
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: url)
    print(url.path)
}

let blue = (rgb(0x5AB8FF), rgb(0x0A6CFF)), white = rgb(0xFFFFFF), black = rgb(0x000000)

// macOS: app icon, menu bar template, centre of the pairing QR
let set = FileManager.default.temporaryDirectory.appendingPathComponent("Unseal.iconset")
try? FileManager.default.removeItem(at: set)
for pt in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        // small sizes need a larger mark to stay legible
        let data = render(pt * scale, mark: pt <= 32 ? 0.58 : 0.5, background: .tile, ring: blue, keyhole: white)
        try write(data, set.appendingPathComponent("icon_\(pt)x\(pt)\(scale == 2 ? "@2x" : "").png"))
    }
}
let tool = Process()
tool.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
tool.arguments = ["-c", "icns", set.path, "-o", here.appendingPathComponent("Unseal.icns").path]
try tool.run(); tool.waitUntilExit()
precondition(tool.terminationStatus == 0, "iconutil failed")
try write(render(36, mark: 0.92, background: .none, ring: (black, black), keyhole: black), here.appendingPathComponent("tray.png"))
try write(render(512, mark: 0.5, background: .tile, ring: blue, keyhole: white), here.appendingPathComponent("logo.png"))
