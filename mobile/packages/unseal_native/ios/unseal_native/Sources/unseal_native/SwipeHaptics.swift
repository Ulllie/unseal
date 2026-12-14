import Foundation
import CoreHaptics

/// Haptics of the swipe: an even hum that grows with the movement, clicks on top of it at equal distances and
/// a dense hit at the end. Does nothing, silently, without a Taptic Engine.
@MainActor
final class SwipeHaptics {
    private var engine: CHHapticEngine?
    private var hum: CHHapticAdvancedPatternPlayer?
    private var lastStep = 0
    private static let steps = 14.0

    /// Ahead of time, so that the first response is not late.
    func prepare() {
        guard engine == nil, CHHapticEngine.capabilitiesForHardware().supportsHaptics else { return }
        engine = try? CHHapticEngine()
        engine?.playsHapticsOnly = true
        // The system may stop the engine by itself (a call, leaving the screen): it is started again before a swipe.
        engine?.resetHandler = { [weak self] in Task { @MainActor in self?.hum = nil } }
        try? engine?.start()
    }

    func begin() {
        prepare()
        guard let engine else { return }
        try? engine.start()
        lastStep = 0
        tap(intensity: 0.5, sharpness: 0.4)
        let event = CHHapticEvent(eventType: .hapticContinuous, parameters: [
            CHHapticEventParameter(parameterID: .hapticIntensity, value: 1),
            CHHapticEventParameter(parameterID: .hapticSharpness, value: 0.1),
        ], relativeTime: 0, duration: 30)
        hum = try? engine.makeAdvancedPlayer(with: CHHapticPattern(events: [event], parameters: []))
        update(0)
        try? hum?.start(atTime: CHHapticTimeImmediate)
    }

    func update(_ progress: Double) {
        let p = Float(min(1, max(0, progress)))
        try? hum?.sendParameters([
            CHHapticDynamicParameter(parameterID: .hapticIntensityControl, value: 0.12 + 0.48 * p * p, relativeTime: 0),
            CHHapticDynamicParameter(parameterID: .hapticSharpnessControl, value: 0.4 * p, relativeTime: 0),
        ], atTime: CHHapticTimeImmediate)
        let step = Int(Double(p) * Self.steps)
        if step != lastStep {
            lastStep = step
            tap(intensity: 0.3 + 0.5 * p, sharpness: 0.3 + 0.5 * p)
        }
    }

    /// Let go half way: the hum dies down, the knob goes back softly.
    func cancel() {
        stopHum()
        tap(intensity: 0.35, sharpness: 0.1)
    }

    func finish() {
        stopHum()
        tap(intensity: 1, sharpness: 0.7)
        tap(intensity: 0.7, sharpness: 0.2, after: 0.09)
    }

    /// The screen went away in the middle of a swipe.
    func stopHum() {
        try? hum?.stop(atTime: CHHapticTimeImmediate)
        hum = nil
    }

    private func tap(intensity: Float, sharpness: Float, after delay: TimeInterval = 0) {
        let event = CHHapticEvent(eventType: .hapticTransient, parameters: [
            CHHapticEventParameter(parameterID: .hapticIntensity, value: intensity),
            CHHapticEventParameter(parameterID: .hapticSharpness, value: sharpness),
        ], relativeTime: delay)
        guard let pattern = try? CHHapticPattern(events: [event], parameters: []) else { return }
        try? engine?.makePlayer(with: pattern).start(atTime: CHHapticTimeImmediate)
    }
}
