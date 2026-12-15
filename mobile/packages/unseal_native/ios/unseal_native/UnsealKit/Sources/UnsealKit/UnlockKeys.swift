import Foundation
import CryptoKit
import LocalAuthentication
import Security

/// P_unlock: a P-256 key agreement key. The private part never leaves the provider.
public protocol UnlockKeyProvider: Sendable {
    /// true if the keys of this provider live in hardware (Secure Enclave).
    var isHardwareBacked: Bool { get }
    /// Create a new key. `blob` is kept in the Keychain, `publicKey` is SEC1 uncompressed, 65 B.
    func createKey() throws -> (blob: Data, publicKey: Data)
    /// Z_p = ECDH(P_unlock, ePub): the raw X coordinate, 32 B. Requires biometrics.
    /// The caller must wipe the result. Cancelling the task takes the question off the screen.
    func sharedSecret(blob: Data, peerPublicKey: Data, reason: String) async throws -> Data
}

/// Secure Enclave: `[.privateKeyUsage, .biometryCurrentSet]`, no passcode fallback.
public struct SecureEnclaveUnlockKeyProvider: UnlockKeyProvider {
    public init() {}
    public var isHardwareBacked: Bool { true }

    public static var isAvailable: Bool { SecureEnclave.isAvailable }

    public func createKey() throws -> (blob: Data, publicKey: Data) {
        guard SecureEnclave.isAvailable else { throw UnsealError.secureEnclaveUnavailable }
        var cfErr: Unmanaged<CFError>?
        guard let ac = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .biometryCurrentSet], &cfErr) else {
            throw UnsealError.keychain(Int32((cfErr?.takeRetainedValue() as Error?).map { ($0 as NSError).code } ?? -1))
        }
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: ac)
        return (key.dataRepresentation, key.publicKey.x963Representation)
    }

    public func sharedSecret(blob: Data, peerPublicKey: Data, reason: String) async throws -> Data {
        guard SecureEnclave.isAvailable else { throw UnsealError.secureEnclaveUnavailable }
        // A new context for every operation: biometrics are never reused.
        let ctx = LAContext()
        ctx.touchIDAuthenticationAllowableReuseDuration = 0
        ctx.localizedReason = reason
        ctx.localizedFallbackTitle = ""            // no "Enter Passcode" button
        // Check first that biometrics are enrolled and available. The policy has NO passcode.
        var laErr: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &laErr) else {
            throw Self.unavailable(laErr)
        }
        do {
            let peer = try P256.KeyAgreement.PublicKey(x963Representation: peerPublicKey)
            let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: blob, authenticationContext: ctx)
            // The call blocks until the user answers; only invalidating the context ends it earlier.
            let ss = try await withTaskCancellationHandler { try key.sharedSecretFromKeyAgreement(with: peer) } onCancel: { ctx.invalidate() }
            return ss.withUnsafeBytes { Data($0) }
        } catch let e as UnsealError {
            throw e
        } catch {
            throw Self.map(error)
        }
    }

    /// Why biometrics will not start. The key is invalid only if the device has no biometrics any more.
    static func unavailable(_ e: NSError?) -> UnsealError {
        switch e.flatMap({ LAError.Code(rawValue: $0.code) }) {
        case .biometryLockout: return .biometryLockedOut
        case .biometryNotEnrolled, .passcodeNotSet: return .unlockKeyInvalidated
        default: return .biometryUnavailable
        }
    }

    static func map(_ error: Error) -> UnsealError {
        let ns = error as NSError
        if ns.domain == LAError.errorDomain {
            switch LAError.Code(rawValue: ns.code) {
            case .biometryLockout: return .biometryLockedOut
            case .biometryNotAvailable: return .biometryUnavailable
            case .biometryNotEnrolled: return .unlockKeyInvalidated
            default: return .biometryCancelled   // cancelled or the face did not match: can be retried
            }
        }
        if ns.domain == NSOSStatusErrorDomain {
            switch OSStatus(truncatingIfNeeded: ns.code) {
            case errSecUserCanceled: return .biometryCancelled
            case errSecInteractionNotAllowed, errSecNotAvailable: return .biometryUnavailable
            default: break
            }
        }
        if case CryptoKitError.incorrectParameterSize = error { return .protocolViolation("bad e_pub") }
        // After the set of biometrics has changed Security.framework returns errSecAuthFailed / errSecItemNotFound / errSecInvalidKey...
        return .unlockKeyInvalidated
    }
}

#if DEBUG
/// Software P-256. DEBUG ONLY: the simulator and the macOS CLI.
public struct SoftwareUnlockKeyProvider: UnlockKeyProvider {
    public init() {}
    public var isHardwareBacked: Bool { false }
    public func createKey() throws -> (blob: Data, publicKey: Data) {
        let k = P256.KeyAgreement.PrivateKey()
        return (k.rawRepresentation, k.publicKey.x963Representation)
    }
    public func sharedSecret(blob: Data, peerPublicKey: Data, reason: String) async throws -> Data {
        let k = try P256.KeyAgreement.PrivateKey(rawRepresentation: blob)
        let peer = try P256.KeyAgreement.PublicKey(x963Representation: peerPublicKey)
        let ss = try k.sharedSecretFromKeyAgreement(with: peer)
        return ss.withUnsafeBytes { Data($0) }
    }
}
#endif

public enum UnlockKeyProviders {
    /// Release: Secure Enclave only, otherwise refuse.
    /// DEBUG: Secure Enclave, or a software key on the simulator.
    public static func makeDefault() throws -> UnlockKeyProvider {
        if SecureEnclave.isAvailable { return SecureEnclaveUnlockKeyProvider() }
        #if DEBUG && targetEnvironment(simulator)
        return SoftwareUnlockKeyProvider()
        #else
        throw UnsealError.secureEnclaveUnavailable
        #endif
    }
    /// The provider for a given record (only a DEBUG build can have created a software key).
    public static func provider(for record: PairingRecord) throws -> UnlockKeyProvider {
        if record.softwareKey {
            #if DEBUG
            return SoftwareUnlockKeyProvider()
            #else
            throw UnsealError.secureEnclaveUnavailable
            #endif
        }
        return SecureEnclaveUnlockKeyProvider()
    }
}

public extension Data {
    /// Overwrites the contents, as far as Swift allows.
    mutating func wipe() {
        guard !isEmpty else { return }
        resetBytes(in: startIndex..<endIndex)
    }
}
