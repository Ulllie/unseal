// Draws the symbols of the Android app: turns glyphs of Material Icons (Apache-2.0, shipped with Flutter) into vector
// drawables of the plugin. iOS draws SF Symbols by itself. The result is in git; run it only to change the set.
//   swift scripts/make-android-symbols.swift <flutter>/bin/cache/artifacts/material_fonts/MaterialIcons-Regular.otf
import CoreText
import Foundation

let symbols: [(String, UInt32)] = [
    ("settings", 0xf36e), ("laptop", 0xf151), ("lock", 0xf889), ("lock_slash", 0xf000e), ("qr", 0xf00cc),
    ("shield", 0xf013e), ("chevron_right", 0xf63b), ("chevron_left", 0xf63a), ("fingerprint", 0xf762), ("plus", 0xf537),
    ("check", 0xf636), ("swipe", 0xf05bd), ("tap", 0xf453), ("warning", 0xf02a0), ("warning_fill", 0xf02a1), ("sync", 0xf0207),
]
let out = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../packages/unseal_native/android/src/main/res/drawable")
let source = URL(fileURLWithPath: CommandLine.arguments[1]) as CFURL
let font = CTFontCreateWithGraphicsFont(CGFont(CGDataProvider(url: source)!)!, 24, nil, nil)
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)

func text(_ v: CGFloat) -> String { String(format: "%g", (Double(v) * 1000).rounded() / 1000) }

for (name, code) in symbols {
    let chars = Array(String(UnicodeScalar(code)!).utf16)
    var glyphs = [CGGlyph](repeating: 0, count: chars.count)
    guard CTFontGetGlyphsForCharacters(font, chars, &glyphs, chars.count), let path = CTFontCreatePathForGlyph(font, glyphs[0], nil) else { fatalError(name) }
    // Fonts grow upwards from the baseline, drawables downwards from the top.
    func point(_ p: CGPoint) -> String { "\(text(p.x)),\(text(24 - p.y))" }
    var data = ""
    path.applyWithBlock { e in
        let p = e.pointee.points
        switch e.pointee.type {
        case .moveToPoint: data += "M" + point(p[0])
        case .addLineToPoint: data += "L" + point(p[0])
        case .addQuadCurveToPoint: data += "Q" + point(p[0]) + " " + point(p[1])
        case .addCurveToPoint: data += "C" + point(p[0]) + " " + point(p[1]) + " " + point(p[2])
        case .closeSubpath: data += "Z"
        @unknown default: fatalError(name)
        }
    }
    let xml = """
    <vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">
        <path android:fillColor="#FFFFFF" android:pathData="\(data)" />
    </vector>

    """
    try xml.write(to: out.appending(path: "unseal_\(name).xml"), atomically: true, encoding: .utf8)
    print(name, path.boundingBoxOfPath)
}
