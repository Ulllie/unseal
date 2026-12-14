// Touch ID protected Secure Enclave key (P-256 key agreement). C ABI via @_cdecl.
// `.biometryCurrentSet`: the Secure Enclave uses the key only after Touch ID (no password fallback) and
// never again once fingerprints are added or removed.
import CryptoKit
import Foundation
import LocalAuthentication

/// 0 ready, 1 no sensor connected, 2 no fingerprints enrolled, 3 unavailable right now.
@_cdecl("unseal_bio_state")
public func unseal_bio_state() -> Int32 {
    var err: NSError?
    if LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err) { return 0 }
    guard let err, err.domain == LAError.errorDomain else { return 3 }
    switch LAError.Code(rawValue: err.code) {
    case .biometryNotAvailable, .biometryNotPaired, .biometryDisconnected: return 1
    case .biometryNotEnrolled: return 2
    default: return 3
    }
}

/// Digest of the enrolled fingerprints. Returns its length, 0 when it cannot be read.
@_cdecl("unseal_bio_enrolled_set")
public func unseal_bio_enrolled_set(_ out: UnsafeMutablePointer<UInt8>, _ capacity: Int) -> Int {
    let ctx = LAContext()
    guard ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil),
          let state = ctx.evaluatedPolicyDomainState, state.count <= capacity else { return 0 }
    state.copyBytes(to: out, count: state.count)
    return state.count
}

@_cdecl("unseal_bio_create")
public func unseal_bio_create(_ out_pub: UnsafeMutablePointer<UInt8>, _ out_rep: UnsafeMutablePointer<UInt8>, _ rep_len: UnsafeMutablePointer<Int>) -> Int32 {
    guard let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .biometryCurrentSet], nil),
          let key = try? SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: access) else { return -1 }
    let rep = key.dataRepresentation
    if rep.count > rep_len.pointee { return -2 }
    key.publicKey.x963Representation.copyBytes(to: out_pub, count: 65)
    rep.copyBytes(to: out_rep, count: rep.count)
    rep_len.pointee = rep.count
    return 0
}

private final class Prompts: @unchecked Sendable {
    static let shared = Prompts()
    private let lock = NSLock()
    private var open: [UInt64: LAContext] = [:]
    private var cancelled: Set<UInt64> = []

    /// A fresh context per prompt, so one touch never counts twice. `nil` if already cancelled.
    func begin(_ id: UInt64) -> LAContext? {
        lock.lock(); defer { lock.unlock() }
        if cancelled.remove(id) != nil { return nil }
        let ctx = LAContext()
        ctx.touchIDAuthenticationAllowableReuseDuration = 0
        ctx.localizedFallbackTitle = ""
        open[id] = ctx
        return ctx
    }
    func end(_ id: UInt64) {
        lock.lock(); defer { lock.unlock() }
        open[id] = nil
    }
    func cancel(_ id: UInt64) {
        lock.lock()
        let ctx = open.removeValue(forKey: id)
        if ctx == nil {
            // not started yet, or (usual) finished long ago: ids are never reused, keep the set small
            if cancelled.count > 64 { cancelled.removeAll() }
            cancelled.insert(id)
        }
        lock.unlock()
        ctx?.invalidate()
    }
}

/// ECDH behind the system Touch ID prompt; blocks until it is answered. Not for the main thread.
@_cdecl("unseal_bio_ecdh")
public func unseal_bio_ecdh(_ rep: UnsafePointer<UInt8>, _ rep_len: Int, _ peer_pub: UnsafePointer<UInt8>, _ reason: UnsafePointer<CChar>, _ prompt: UInt64, _ out_x: UnsafeMutablePointer<UInt8>) -> Int32 {
    guard let ctx = Prompts.shared.begin(prompt) else { return Int32(LAError.appCancel.rawValue) }
    defer { Prompts.shared.end(prompt) }
    ctx.localizedReason = String(cString: reason)
    do {
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: Data(bytes: rep, count: rep_len), authenticationContext: ctx)
        let peer = try P256.KeyAgreement.PublicKey(x963Representation: Data(bytes: peer_pub, count: 65))
        let z = try key.sharedSecretFromKeyAgreement(with: peer)
        z.withUnsafeBytes { UnsafeMutableRawBufferPointer(start: out_x, count: 32).copyMemory(from: UnsafeRawBufferPointer(rebasing: $0[0..<32])) }
        return 0
    } catch {
        let code = (error as NSError).code
        return code == 0 ? -1 : Int32(truncatingIfNeeded: code)
    }
}

@_cdecl("unseal_bio_cancel")
public func unseal_bio_cancel(_ prompt: UInt64) { Prompts.shared.cancel(prompt) }

/// Touch ID or the login password of this Mac. Blocks; not for the main thread. 0: confirmed.
@_cdecl("unseal_owner_confirm")
public func unseal_owner_confirm(_ reason: UnsafePointer<CChar>) -> Int32 {
    final class Answer: @unchecked Sendable { var code: Int32 = -1 }
    let (ctx, done, answer) = (LAContext(), DispatchSemaphore(value: 0), Answer())
    ctx.touchIDAuthenticationAllowableReuseDuration = 0
    ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: String(cString: reason)) { ok, error in
        let code = (error as NSError?).map { Int32(truncatingIfNeeded: $0.code) } ?? -1
        answer.code = ok ? 0 : (code == 0 ? -1 : code)
        done.signal()
    }
    done.wait()
    return answer.code
}
