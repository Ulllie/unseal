// Secure Enclave P-256 key agreement shim for Unseal (CryptoKit). C ABI via @_cdecl.
// Keys are non-extractable; `dataRepresentation` is an opaque blob only usable inside this Mac's SEP.
import CryptoKit
import Foundation

@_cdecl("unseal_se_available")
public func unseal_se_available() -> Int32 {
    return SecureEnclave.isAvailable ? 1 : 0
}

/// Creates a key. Writes SEC1 uncompressed pubkey (65 bytes) and the dataRepresentation blob.
/// Returns 0 on success, negative on error. `*rep_len` is in/out (capacity in, length out).
@_cdecl("unseal_se_create")
public func unseal_se_create(_ out_pub: UnsafeMutablePointer<UInt8>, _ out_rep: UnsafeMutablePointer<UInt8>, _ rep_len: UnsafeMutablePointer<Int>) -> Int32 {
    do {
        let k = try SecureEnclave.P256.KeyAgreement.PrivateKey()
        let pub = k.publicKey.x963Representation
        let rep = k.dataRepresentation
        if rep.count > rep_len.pointee { return -2 }
        pub.copyBytes(to: out_pub, count: pub.count)
        rep.copyBytes(to: out_rep, count: rep.count)
        rep_len.pointee = rep.count
        return 0
    } catch {
        return -1
    }
}

@_cdecl("unseal_se_public")
public func unseal_se_public(_ rep: UnsafePointer<UInt8>, _ rep_len: Int, _ out_pub: UnsafeMutablePointer<UInt8>) -> Int32 {
    do {
        let k = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: Data(bytes: rep, count: rep_len))
        let pub = k.publicKey.x963Representation
        pub.copyBytes(to: out_pub, count: pub.count)
        return 0
    } catch {
        return -1
    }
}

/// ECDH: writes the raw 32-byte X coordinate.
@_cdecl("unseal_se_ecdh")
public func unseal_se_ecdh(_ rep: UnsafePointer<UInt8>, _ rep_len: Int, _ peer_pub: UnsafePointer<UInt8>, _ out_x: UnsafeMutablePointer<UInt8>) -> Int32 {
    do {
        let k = try SecureEnclave.P256.KeyAgreement.PrivateKey(dataRepresentation: Data(bytes: rep, count: rep_len))
        let peer = try P256.KeyAgreement.PublicKey(x963Representation: Data(bytes: peer_pub, count: 65))
        let s = try k.sharedSecretFromKeyAgreement(with: peer)
        s.withUnsafeBytes { raw in
            raw.copyBytes(to: UnsafeMutableRawBufferPointer(start: out_x, count: 32))
        }
        return 0
    } catch {
        return -1
    }
}
