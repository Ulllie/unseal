import Foundation

public extension Data {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
    init?(hex: String) {
        guard hex.count % 2 == 0 else { return nil }
        var d = Data(); var i = hex.startIndex
        while i < hex.endIndex {
            let j = hex.index(i, offsetBy: 2)
            guard let b = UInt8(hex[i..<j], radix: 16) else { return nil }
            d.append(b); i = j
        }
        self = d
    }
}

/// A name sent by the other side, made safe to show in a security question: one short line
/// without control and invisible characters that could reorder or hide the text.
func cleanText(_ raw: String, max: Int, fallback: String) -> String {
    let visible = raw.unicodeScalars.filter {
        switch $0.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator, .privateUse, .surrogate, .unassigned: return false
        default: return true
        }
    }
    let s = String(String.UnicodeScalarView(visible.prefix(max))).trimmingCharacters(in: .whitespaces)
    return s.isEmpty ? fallback : s
}

extension UnlockRequest {
    func cleaned() -> UnlockRequest {
        var r = self
        r.desktop = cleanText(desktop, max: 60, fallback: "Mac")
        r.browser = cleanText(browser, max: 60, fallback: "браузере")
        r.account = cleanText(account, max: 80, fallback: "аккаунт без имени")
        r.ttlMs = min(ttlMs, 120_000)
        return r
    }
}

/// The decoded QR code.
public struct PairingInvite: Equatable, Sendable {
    public var desktopId: Data      // 16
    public var desktopStaticPub: Data // 32
    public var pskQR: Data          // 32
    public var addresses: [String]
    public var port: UInt16
    public var expiresAt: UInt64    // unix seconds
    public var desktopName: String
    public init(desktopId: Data, desktopStaticPub: Data, pskQR: Data, addresses: [String], port: UInt16, expiresAt: UInt64, desktopName: String) {
        self.desktopId = desktopId; self.desktopStaticPub = desktopStaticPub; self.pskQR = pskQR
        self.addresses = addresses; self.port = port; self.expiresAt = expiresAt; self.desktopName = desktopName
    }
}

/// A paired Mac. Stored as a whole in the Keychain (ThisDeviceOnly).
/// Holds secrets (`pStaticPriv`, `pskLT`, `kDisc`): never log it.
public struct PairingRecord: Codable, Equatable, Sendable, Identifiable {
    public var id: Data { desktopId }
    public var desktopId: Data
    public var desktopName: String
    public var desktopStaticPub: Data
    public var phoneId: Data
    public var pStaticPriv: Data      // X25519, software
    public var pStaticPub: Data
    public var unlockKeyBlob: Data    // SE dataRepresentation (DEBUG: raw software key)
    public var unlockPub: Data        // 65 B SEC1
    public var pskLT: Data
    public var kDisc: Data
    public var pairedAt: Date
    public var softwareKey: Bool      // true only in DEBUG builds
    public init(desktopId: Data, desktopName: String, desktopStaticPub: Data, phoneId: Data, pStaticPriv: Data, pStaticPub: Data, unlockKeyBlob: Data, unlockPub: Data, pskLT: Data, kDisc: Data, pairedAt: Date, softwareKey: Bool) {
        self.desktopId = desktopId; self.desktopName = desktopName; self.desktopStaticPub = desktopStaticPub
        self.phoneId = phoneId; self.pStaticPriv = pStaticPriv; self.pStaticPub = pStaticPub
        self.unlockKeyBlob = unlockKeyBlob; self.unlockPub = unlockPub; self.pskLT = pskLT; self.kDisc = kDisc
        self.pairedAt = pairedAt; self.softwareKey = softwareKey
    }
}

/// Contents of pair_accept.
public struct PairAccept: Sendable, Equatable {
    public var desktopId: Data, name: String, pskLT: Data, kDisc: Data
    public init(desktopId: Data, name: String, pskLT: Data, kDisc: Data) {
        self.desktopId = desktopId; self.name = name; self.pskLT = pskLT; self.kDisc = kDisc
    }
}

/// A request from `pending`. Lives in memory only, never written to disk.
public struct UnlockRequest: Sendable, Equatable, Identifiable {
    public var id: Data { rid }
    public var rid: Data
    public var kind: String
    public var desktop: String
    public var browser: String
    public var account: String
    public var ttlMs: UInt32
    public var slotId: Data
    public var ePub: Data
    /// Monotonic time of arrival (does not depend on the clock of the Mac).
    public var receivedAt: ContinuousClock.Instant
    public init(rid: Data, kind: String = "unlock", desktop: String, browser: String, account: String, ttlMs: UInt32, slotId: Data, ePub: Data, receivedAt: ContinuousClock.Instant = .now) {
        self.rid = rid; self.kind = kind; self.desktop = desktop; self.browser = browser; self.account = account
        self.ttlMs = ttlMs; self.slotId = slotId; self.ePub = ePub; self.receivedAt = receivedAt
    }
    public func remaining(at now: ContinuousClock.Instant = .now) -> Duration {
        let left = Duration.milliseconds(Int64(ttlMs)) - (now - receivedAt)
        return left < .zero ? .zero : left
    }
    public func remainingSeconds(at now: ContinuousClock.Instant = .now) -> Int {
        let c = remaining(at: now).components
        return Int(c.seconds) + (c.attoseconds > 0 ? 1 : 0)
    }
}

public enum ResultStatus: String, Sendable { case ok, expired, unknown, decryptFailed = "decrypt_failed", cancelled }

/// Messages from the phone to the desktop.
public enum PhoneMessage: Sendable, Equatable {
    case hello(app: String)
    case pairReq(phoneId: Data, name: String, pUnlock: Data)
    case pairConfirm
    case pairCancel
    case getPending
    case approve(rid: Data, share: Data)
    case deny(rid: Data)
    case unpair
    case error(code: String)
}

/// Messages from the desktop to the phone.
public enum DesktopMessage: Sendable, Equatable {
    case helloAck(app: String, name: String)
    case pairAccept(PairAccept)
    case pairReject(reason: String)
    case pending([UnlockRequest])
    case result(rid: Data, status: String)
    case error(code: String)
}
