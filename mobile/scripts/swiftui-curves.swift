// Samples the curves of the original SwiftUI animations into test/fixtures/swiftui_curves.json, which the Dart
// tests compare with. Run on macOS 14 or later: swift mobile/scripts/swiftui-curves.swift
import Foundation
import SwiftUI

let step = 0.02

func spring(_ duration: Double, _ bounce: Double) -> [Double] {
    let s = Spring(duration: duration, bounce: bounce)
    return stride(from: 0, through: 1.5, by: step).map { s.value(target: 1.0, time: $0) }
}

func frames(_ initial: Double, _ duration: Double, @KeyframesBuilder<Double> _ content: () -> some Keyframes<Double>) -> [Double] {
    let line = KeyframeTimeline(initialValue: initial, content: content)
    return stride(from: 0, through: duration, by: step).map { line.value(time: $0) }
}

var out: [String: [Double]] = [:]
for (d, b) in [(0.7, 0.12), (0.6, 0.28), (0.55, 0.35), (0.45, 0.25), (0.25, 0.3), (0.25, 0.0)] { out["spring \(d) \(b)"] = spring(d, b) }

out["shake"] = frames(0, 0.48) {
    KeyframeTrack { CubicKeyframe(-9, duration: 0.08); CubicKeyframe(8, duration: 0.08); CubicKeyframe(-6, duration: 0.08)
        CubicKeyframe(4, duration: 0.08); CubicKeyframe(-2, duration: 0.08); CubicKeyframe(0, duration: 0.08) }
}
out["breath"] = frames(1, 0.7) {
    KeyframeTrack { SpringKeyframe(1.07, duration: 0.25, spring: .snappy); SpringKeyframe(1.0, duration: 0.45, spring: .bouncy) }
}
out["knock"] = frames(0, 0.92) {
    KeyframeTrack { LinearKeyframe(0, duration: 0.5); CubicKeyframe(-3.5, duration: 0.17); CubicKeyframe(0, duration: 0.25) }
}
out["orbit"] = frames(0, 1.1) { KeyframeTrack { CubicKeyframe(360, duration: 1.1) } }
out["ripple scale"] = frames(1, 3.05) {
    KeyframeTrack { LinearKeyframe(1, duration: 0.35); CubicKeyframe(1.2, duration: 2.2); LinearKeyframe(1.2, duration: 0.5) }
}
out["ripple opacity"] = frames(0, 3.05) {
    KeyframeTrack { LinearKeyframe(0, duration: 0.35); LinearKeyframe(0.55, duration: 0.01); CubicKeyframe(0, duration: 2.19); LinearKeyframe(0, duration: 0.5) }
}
out["badge scale"] = frames(1, 3.7) {
    KeyframeTrack { LinearKeyframe(1, duration: 0.9); CubicKeyframe(1.55, duration: 1.6); LinearKeyframe(1.55, duration: 1.2) }
}
out["badge opacity"] = frames(0, 3.7) {
    KeyframeTrack { LinearKeyframe(0, duration: 0.9); LinearKeyframe(0.6, duration: 0.01); CubicKeyframe(0, duration: 1.59); LinearKeyframe(0, duration: 1.2) }
}

let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../test/fixtures/swiftui_curves.json").standardized
try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
let rounded = out.mapValues { $0.map { NSDecimalNumber(string: String(format: "%.5f", $0)) } }
try JSONSerialization.data(withJSONObject: ["step": step, "curves": rounded] as [String: Any], options: [.sortedKeys]).write(to: file)
for k in ["shake", "breath", "knock", "orbit"] { print(k, out[k]!.enumerated().filter { $0.offset % 2 == 0 }.map { String(format: "%.3f", $0.element) }.joined(separator: " ")) }
