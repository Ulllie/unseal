import Foundation

/// The seam between the Swift logic and the protocol core `unseal-proto` (Rust, UniFFI).
/// Noise, CBOR, KDF, SAS, QR decoding and the mDNS tag live ONLY behind this protocol.
/// The real implementation is `UnsealProtoFFIBackend` (on top of the generated bindings);
/// the tests have `FakeProtoBackend`.
public protocol NoiseTransportState: AnyObject {
    func encrypt(_ plaintext: Data) throws -> Data
    func decrypt(_ ciphertext: Data) throws -> Data
}

public protocol NoiseInitiator: AnyObject {
    /// The next outgoing handshake message (empty payload).
    func writeMessage() throws -> Data
    /// Read an incoming handshake message. Throws on wrong keys or PSK.
    func readMessage(_ message: Data) throws
    var isFinished: Bool { get }
    /// Finish: the transport state and the handshake hash (for the SAS).
    func finish() throws -> (transport: NoiseTransportState, handshakeHash: Data)
}

public enum NoiseContext: Sendable {
    case pair, session
    public var prologue: Data {
        switch self {
        case .pair: return Data("unseal/pair/v1".utf8)
        case .session: return Data("unseal/session/v1".utf8)
        }
    }
}

public protocol ProtoBackend: Sendable {
    func parseInvite(_ uri: String) throws -> PairingInvite
    /// X25519 for P_static.
    func generateStaticKeypair() throws -> (priv: Data, pub: Data)
    func newInitiator(context: NoiseContext, psk: Data, localPriv: Data, remotePub: Data) throws -> NoiseInitiator
    func encode(_ message: PhoneMessage) throws -> Data
    func decode(_ bytes: Data) throws -> DesktopMessage
    /// "123 456"
    func sas(handshakeHash: Data) throws -> String
    /// HKDF of the share. The caller wipes `zp`.
    func phoneShare(zp: Data, slotId: Data, desktopId: Data, phoneId: Data, unlockPub: Data, ePub: Data) throws -> Data
    /// Whether the TXT tag `t=` (16 hex) matches k_disc for the windows -1/0/+1.
    func matchesSessionTag(kDisc: Data, tagHex: String, unixSeconds: UInt64) -> Bool
    /// An unencrypted refusal before the handshake: the error code if the frame is a CBOR `error`.
    /// Not authenticated: only a hint for the UI.
    func decodePreHandshakeError(_ frame: Data) -> String?
    func matchesPairTag(pskQR: Data, tagHex: String) -> Bool
}
