import Flutter
import UIKit

/// System symbols and haptics.
@MainActor
final class PlatformUi: NSObject, @preconcurrency PlatformUiApi {
    private let swipe = SwipeHaptics()

    func symbol(name: String, size: Double, weight: SymbolWeight) throws -> SymbolImage? {
        let weights: [SymbolWeight: UIImage.SymbolWeight] = [.regular: .regular, .medium: .medium, .semibold: .semibold]
        let config = UIImage.SymbolConfiguration(pointSize: size, weight: weights[weight] ?? .regular)
        guard let image = UIImage(systemName: name, withConfiguration: config)?.withTintColor(.white, renderingMode: .alwaysOriginal) else { return nil }
        let format = UIGraphicsImageRendererFormat()
        format.scale = 3
        let png = UIGraphicsImageRenderer(size: image.size, format: format).pngData { _ in image.draw(at: .zero) }
        return SymbolImage(png: FlutterStandardTypedData(bytes: png), width: image.size.width, height: image.size.height, scale: 3)
    }

    func feedback(kind: Haptic) throws {
        switch kind {
        case .success: UINotificationFeedbackGenerator().notificationOccurred(.success)
        case .error: UINotificationFeedbackGenerator().notificationOccurred(.error)
        case .light: UIImpactFeedbackGenerator(style: .light).impactOccurred()
        }
    }

    func swipePrepare() throws { swipe.prepare() }
    func swipeBegin() throws { swipe.begin() }
    func swipeUpdate(progress: Double) throws { swipe.update(progress) }
    func swipeCancel() throws { swipe.cancel() }
    func swipeFinish() throws { swipe.finish() }
    func swipeStop() throws { swipe.stopHum() }
}
