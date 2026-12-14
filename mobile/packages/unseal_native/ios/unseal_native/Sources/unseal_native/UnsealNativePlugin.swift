import Flutter
import LocalAuthentication
import UIKit
import UnsealFFIBackend
import UnsealKit

/// Connects the app state to Dart. Decides nothing itself: `AppController` does.
public final class UnsealNativePlugin: NSObject, FlutterPlugin {
    public static func register(with registrar: FlutterPluginRegistrar) {
        MainActor.assumeIsolated {
            let host = HostApi(messenger: registrar.messenger())
            UnsealHostApiSetup.setUp(binaryMessenger: registrar.messenger(), api: host)
            PlatformUiApiSetup.setUp(binaryMessenger: registrar.messenger(), api: PlatformUi())
            registrar.register(QRScannerFactory { [weak host] in host?.model.beginPairing(uri: $0) }, withId: "unseal/qr-scanner")
        }
    }
}

@MainActor
final class HostApi: NSObject, @preconcurrency UnsealHostApi {
    let model = AppController(backend: UnsealProtoFFIBackend(), store: KeychainPairingStore())
    private let dart: UnsealFlutterApi
    private var started = false

    init(messenger: FlutterBinaryMessenger) {
        dart = UnsealFlutterApi(binaryMessenger: messenger)
        super.init()
        let center = NotificationCenter.default
        // The network lives until the app goes to the background. It must survive `willResignActive`: that also comes
        // while Face ID is on screen, and the approval would go into a cancelled connection.
        center.addObserver(self, selector: #selector(appeared), name: UIApplication.didBecomeActiveNotification, object: nil)
        center.addObserver(self, selector: #selector(left), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    @objc private func appeared() { if started { model.startMonitoring() } }
    @objc private func left() { model.stopMonitoring() }

    func start() throws -> Snapshot {
        if !started {
            started = true
            model.onChange = { [weak self] in self?.send() }
            if UIApplication.shared.applicationState != .background { model.startMonitoring() }
        }
        return snapshot()
    }

    private func send() {
        let now = snapshot()
        Task { try? await dart.onSnapshot(snapshot: now) }
    }

    /// Commands name the request they were given for: it may have been replaced on screen meanwhile.
    private func shown(_ id: String) -> PendingItem? { Data(hex: id).flatMap(model.shown(id:)) }

    func approve(requestId: String) throws { if let item = shown(requestId) { model.approve(item) } }
    func deny(requestId: String) throws { if let item = shown(requestId) { model.deny(item) } }
    func retry() throws { model.retry() }
    func dismissFailure() throws { model.dismissFailure() }
    func dismissBanner() throws { model.banner = nil }
    func confirmCodes() throws { model.confirmCodes() }
    func cancelPairing() throws { model.cancelPairing() }
    func removeMac(macId: String) throws {
        if let rec = model.records.first(where: { $0.desktopId.hex == macId }) { model.remove(rec) }
    }

    private static let styleKey = "confirmStyle"
    func setConfirmStyle(style: ConfirmStyle) throws {
        UserDefaults.standard.set(style == .button ? "button" : "swipe", forKey: Self.styleKey)
        send()
    }

    // MARK: snapshot

    private func snapshot() -> Snapshot {
        var failure: FailureInfo?
        if case .failure(let f) = model.flow { failure = FailureInfo(title: f.title, message: f.message, canRetry: model.canRetry) }
        return Snapshot(
            fatal: model.fatal,
            banner: model.banner,
            macs: model.records.map(mac),
            status: model.status,
            phase: phase,
            request: model.flow.item.map(request),
            failure: failure,
            armed: model.armed,
            pendingCount: Int64(model.pending.count),
            successCount: Int64(model.successCount),
            failureCount: Int64(model.failureCount),
            requestCount: Int64(model.requestCount),
            pairing: pairing,
            confirmStyle: UserDefaults.standard.string(forKey: Self.styleKey) == "button" ? .button : .swipe,
            biometryName: Biometry.name,
            biometrySymbol: Biometry.symbol)
    }

    private var phase: Phase {
        switch model.flow {
        case .idle: return .idle
        case .requested: return .requested
        case .authenticating: return .authenticating
        case .sending: return .sending
        case .success: return .success
        case .failure: return .failure
        }
    }

    private func request(_ i: PendingItem) -> RequestInfo {
        let left = i.request.remaining().components
        return RequestInfo(id: i.id.hex, macId: i.desktopId.hex, account: i.request.account, browser: i.request.browser, desktop: i.request.desktop,
                           ttlMs: Int64(i.request.ttlMs), remainingMs: left.seconds * 1000 + left.attoseconds / 1_000_000_000_000_000)
    }

    private func mac(_ r: PairingRecord) -> MacInfo {
        MacInfo(id: r.desktopId.hex, name: r.desktopName, online: model.online.contains(r.desktopId),
                pairedShort: r.pairedAt.formatted(date: .abbreviated, time: .shortened),
                pairedLong: r.pairedAt.formatted(date: .long, time: .shortened),
                keyKind: r.softwareKey ? "ПРОГРАММНЫЙ (debug)" : "Secure Enclave",
                needsRepair: model.repairSuggested == r.desktopId)
    }

    private var pairing: PairInfo {
        switch model.pairUI {
        case .idle: return PairInfo(phase: .idle, noteIsSerious: false)
        case .connecting: return PairInfo(phase: .connecting, noteIsSerious: false)
        case .waitingMac: return PairInfo(phase: .waitingForMac, noteIsSerious: false)
        case .failed(let message): return PairInfo(phase: .failed, noteIsSerious: false, error: message)
        case .sas(let code, let known):
            switch known {
            case .no: return PairInfo(phase: .compareCodes, code: code, noteIsSerious: false)
            case .sameKey(let n):
                return PairInfo(phase: .compareCodes, code: code, note: "«\(n)» уже добавлен. Прежнее сопряжение будет заменено новым.", noteIsSerious: false)
            case .otherKey(let n):
                return PairInfo(phase: .compareCodes, code: code, note: "Этот QR-код выдаёт себя за «\(n)», но ключ у него другой. Так бывает, если Unseal на Mac настроили заново. Если вы этого не делали, нажмите «Не совпадают».", noteIsSerious: true)
            }
        }
    }
}

enum Biometry {
    private static let type: LABiometryType = {
        let ctx = LAContext()
        _ = ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
        return ctx.biometryType
    }()
    static let name = type == .touchID ? "Touch ID" : (type == .opticID ? "Optic ID" : "Face ID")
    static let symbol = type == .touchID ? "touchid" : (type == .opticID ? "opticid" : "faceid")
}
