import Flutter
import UIKit
import VisionKit

/// The camera with a QR scanner. The code holds a secret, so it goes straight to the pairing and never to Dart.
final class QRScannerFactory: NSObject, FlutterPlatformViewFactory {
    private let onCode: @MainActor (String) -> Void
    init(onCode: @escaping @MainActor (String) -> Void) { self.onCode = onCode }

    func create(withFrame frame: CGRect, viewIdentifier: Int64, arguments: Any?) -> FlutterPlatformView {
        MainActor.assumeIsolated { QRScannerView(frame: frame, onCode: onCode) }
    }
}

@MainActor
final class QRScannerView: NSObject, @preconcurrency FlutterPlatformView, DataScannerViewControllerDelegate {
    private let container: ScannerContainer
    private let onCode: @MainActor (String) -> Void
    private var fired = false

    init(frame: CGRect, onCode: @escaping @MainActor (String) -> Void) {
        self.onCode = onCode
        container = ScannerContainer(frame: frame)
        super.init()
        guard DataScannerViewController.isSupported, DataScannerViewController.isAvailable else {
            let label = UILabel(frame: container.bounds)
            label.text = "Камера недоступна"
            label.textColor = .white
            label.textAlignment = .center
            label.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            container.addSubview(label)
            return
        }
        let scanner = DataScannerViewController(recognizedDataTypes: [.barcode(symbologies: [.qr])], qualityLevel: .balanced, isHighlightingEnabled: true)
        scanner.delegate = self
        container.scanner = scanner
    }

    func view() -> UIView { container }

    func dataScanner(_ s: DataScannerViewController, didAdd items: [RecognizedItem], allItems: [RecognizedItem]) {
        guard !fired else { return }
        for case .barcode(let b) in items {
            if let v = b.payloadStringValue, v.hasPrefix("unseal://") { fired = true; s.stopScanning(); onCode(v); return }
        }
    }
}

/// Puts the scanner under the view controller that shows it, as a view controller has to be.
final class ScannerContainer: UIView {
    var scanner: DataScannerViewController?

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard let scanner else { return }
        guard window != nil else {
            scanner.stopScanning()
            scanner.willMove(toParent: nil)
            scanner.view.removeFromSuperview()
            scanner.removeFromParent()
            return
        }
        guard scanner.parent == nil, let parent = owner else { return }
        parent.addChild(scanner)
        scanner.view.frame = bounds
        scanner.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(scanner.view)
        scanner.didMove(toParent: parent)
        try? scanner.startScanning()
    }

    private var owner: UIViewController? {
        var r: UIResponder? = next
        while let x = r { if let vc = x as? UIViewController { return vc }; r = x.next }
        return nil
    }
}
