import Foundation
import UnsealKit
import UnsealProtoFFI

/// `ProtoBackend` on top of the UniFFI bindings of `unseal-proto`. No cryptography and no CBOR here.
public struct UnsealProtoFFIBackend: ProtoBackend {
    public init() {}

    public func parseInvite(_ uri: String) throws -> PairingInvite {
        let q: QrPayload
        do { q = try qrDecode(s: uri) } catch { throw UnsealError.qrMalformed }
        return PairingInvite(desktopId: q.desktopId, desktopStaticPub: q.dStaticPub, pskQR: q.pskQr,
                             addresses: q.addrs, port: q.port, expiresAt: q.exp, desktopName: q.name)
    }

    public func generateStaticKeypair() throws -> (priv: Data, pub: Data) {
        let k = UnsealProtoFFI_generate()
        return (k.privateKey, k.publicKey)
    }

    public func newInitiator(context: NoiseContext, psk: Data, localPriv: Data, remotePub: Data) throws -> NoiseInitiator {
        do {
            let s = try NoiseSession.newInitiator(mode: context == .pair ? .pair : .session,
                                                  localPrivate: localPriv, remotePublic: remotePub, psk: psk)
            return FFIInitiator(session: s)
        } catch { throw UnsealError.backend("\(error)") }
    }

    public func encode(_ m: PhoneMessage) throws -> Data {
        let msg: Message
        switch m {
        case .hello(let app): msg = .hello(proto: 1, app: app, platform: "ios")
        case .pairReq(let id, let n, let u): msg = .pairReq(phoneId: id, name: n, pUnlock: u)
        case .pairConfirm: msg = .pairConfirm
        case .pairCancel: msg = .pairCancel
        case .getPending: msg = .getPending
        case .approve(let r, let s): msg = .approve(rid: r, share: s)
        case .deny(let r): msg = .deny(rid: r)
        case .unpair: msg = .unpair
        case .error(let c): msg = .error(code: c)
        }
        do { return try encodeMessage(msg: msg) } catch { throw UnsealError.backend("\(error)") }
    }

    public func decode(_ bytes: Data) throws -> DesktopMessage {
        let msg: Message
        do { msg = try decodeMessage(bytes: bytes) } catch { throw UnsealError.protocolViolation("\(error)") }
        switch msg {
        case .helloAck(_, let app, let name): return .helloAck(app: app, name: name)
        case .pairAccept(let id, let name, let psk, let kd): return .pairAccept(PairAccept(desktopId: id, name: name, pskLT: psk, kDisc: kd))
        case .pairReject(let r): return .pairReject(reason: r)
        case .pending(let reqs):
            return .pending(reqs.map { UnlockRequest(rid: $0.rid, kind: $0.kind, desktop: $0.desktop, browser: $0.browser,
                                                     account: $0.account, ttlMs: $0.ttlMs, slotId: $0.slotId, ePub: $0.ePub) })
        case .result(let rid, let st): return .result(rid: rid, status: st)
        case .error(let c): return .error(code: c)
        default: throw UnsealError.protocolViolation("unexpected message from desktop")
        }
    }

    public func sas(handshakeHash: Data) throws -> String { sasFromHandshakeHash(handshakeHash: handshakeHash) }

    public func phoneShare(zp: Data, slotId: Data, desktopId: Data, phoneId: Data, unlockPub: Data, ePub: Data) throws -> Data {
        do { return try UnsealProtoFFI_phoneShare(zp, slotId, desktopId, phoneId, unlockPub, ePub) }
        catch { throw UnsealError.backend("\(error)") }
    }

    public func matchesSessionTag(kDisc: Data, tagHex: String, unixSeconds: UInt64) -> Bool {
        sessionDiscTagMatches(kDisc: kDisc, unixSeconds: unixSeconds, tag: tagHex)
    }
    public func decodePreHandshakeError(_ frame: Data) -> String? {
        guard frame.count < 48, case .error(let code)? = try? decodeMessage(bytes: frame) else { return nil }
        return code
    }
    public func matchesPairTag(pskQR: Data, tagHex: String) -> Bool { pairDiscTag(pskQr: pskQR) == tagHex }
}

private final class FFIInitiator: NoiseInitiator, NoiseTransportState, @unchecked Sendable {
    let session: NoiseSession
    init(session: NoiseSession) { self.session = session }
    func writeMessage() throws -> Data { try session.writeHandshake() }
    func readMessage(_ m: Data) throws { try session.readHandshake(msg: m) }
    var isFinished: Bool { session.isHandshakeFinished() }
    func finish() throws -> (transport: NoiseTransportState, handshakeHash: Data) { (self, try session.handshakeHash()) }
    func encrypt(_ p: Data) throws -> Data { try session.encrypt(plaintext: p) }
    func decrypt(_ c: Data) throws -> Data { try session.decrypt(ciphertext: c) }
}

// Aliases of the global UniFFI functions: inside the struct its methods of the same name shadow them.
private func UnsealProtoFFI_generate() -> StaticKeypair { generateStaticKeypair() }
private func UnsealProtoFFI_phoneShare(_ z: Data, _ s: Data, _ d: Data, _ p: Data, _ u: Data, _ e: Data) throws -> Data {
    try phoneShare(zP: z, slotId: s, desktopId: d, phoneId: p, pUnlockPub: u, ePub: e)
}
