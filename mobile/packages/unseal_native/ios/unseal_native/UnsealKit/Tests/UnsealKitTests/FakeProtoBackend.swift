import Foundation
import CryptoKit
@testable import UnsealKit

/// Test double: NOT cryptography, only the shape. Tests the Swift logic, not compatibility with the desktop.
/// The handshake reply is exactly 48 bytes.
let m2 = Data("m2".utf8) + Data(repeating: 0, count: 46)
final class FakeNoise: NoiseTransportState {
    func encrypt(_ p: Data) throws -> Data { p }
    func decrypt(_ c: Data) throws -> Data { c }
}
final class FakeInitiator: NoiseInitiator {
    var done = false
    var fail: Bool
    init(fail: Bool) { self.fail = fail }
    func writeMessage() throws -> Data { Data("m1".utf8) }
    func readMessage(_ m: Data) throws { if fail || m != m2 { throw UnsealError.handshakeFailed }; done = true }
    var isFinished: Bool { done }
    func finish() throws -> (transport: NoiseTransportState, handshakeHash: Data) { (FakeNoise(), Data(SHA256.hash(data: Data("m1m2".utf8)))) }
}

struct FakeProtoBackend: ProtoBackend {
    var failHandshakeRead = false
    var invite = PairingInvite(desktopId: Data(repeating: 1, count: 16), desktopStaticPub: Data(repeating: 2, count: 32),
                               pskQR: Data(repeating: 3, count: 32), addresses: ["127.0.0.1"], port: 1,
                               expiresAt: UInt64.max, desktopName: "Test Mac")
    func parseInvite(_ uri: String) throws -> PairingInvite {
        guard uri.hasPrefix("unseal://") else { throw UnsealError.qrMalformed }
        return invite
    }
    func generateStaticKeypair() throws -> (priv: Data, pub: Data) { (Data(repeating: 7, count: 32), Data(repeating: 8, count: 32)) }
    func newInitiator(context: NoiseContext, psk: Data, localPriv: Data, remotePub: Data) throws -> NoiseInitiator { FakeInitiator(fail: failHandshakeRead) }
    func encode(_ m: PhoneMessage) throws -> Data { try JSONEncoder().encode(Wire.fromPhone(m)) }
    func decode(_ b: Data) throws -> DesktopMessage { try JSONDecoder().decode(Wire.self, from: b).toDesktop() }
    func sas(handshakeHash: Data) throws -> String { "123 456" }
    func phoneShare(zp: Data, slotId: Data, desktopId: Data, phoneId: Data, unlockPub: Data, ePub: Data) throws -> Data {
        Data(SHA256.hash(data: zp + slotId + desktopId + phoneId + unlockPub + ePub))
    }
    func matchesSessionTag(kDisc: Data, tagHex: String, unixSeconds: UInt64) -> Bool { tagHex == kDisc.prefix(8).hex }
    func decodePreHandshakeError(_ frame: Data) -> String? {
        guard frame.count < 48, let w = try? JSONDecoder().decode(Wire.self, from: frame), w.t == "error" else { return nil }
        return w.a["code"]
    }
    func matchesPairTag(pskQR: Data, tagHex: String) -> Bool { tagHex == pskQR.prefix(8).hex }
}

/// JSON wire format for the tests (both sides).
struct Wire: Codable {
    var t: String
    var a: [String: String] = [:]
    var reqs: [[String: String]] = []

    static func fromPhone(_ m: PhoneMessage) -> Wire {
        switch m {
        case .hello(let app): return Wire(t: "hello", a: ["app": app])
        case .pairReq(let id, let n, let u): return Wire(t: "pair_req", a: ["phone_id": id.hex, "name": n, "p_unlock": u.hex])
        case .pairConfirm: return Wire(t: "pair_confirm")
        case .pairCancel: return Wire(t: "pair_cancel")
        case .getPending: return Wire(t: "get_pending")
        case .approve(let r, let s): return Wire(t: "approve", a: ["rid": r.hex, "share": s.hex])
        case .deny(let r): return Wire(t: "deny", a: ["rid": r.hex])
        case .unpair: return Wire(t: "unpair")
        case .error(let c): return Wire(t: "error", a: ["code": c])
        }
    }
    func toPhone() -> PhoneMessage {
        switch t {
        case "hello": return .hello(app: a["app"]!)
        case "pair_req": return .pairReq(phoneId: Data(hex: a["phone_id"]!)!, name: a["name"]!, pUnlock: Data(hex: a["p_unlock"]!)!)
        case "pair_confirm": return .pairConfirm
        case "pair_cancel": return .pairCancel
        case "get_pending": return .getPending
        case "approve": return .approve(rid: Data(hex: a["rid"]!)!, share: Data(hex: a["share"]!)!)
        case "deny": return .deny(rid: Data(hex: a["rid"]!)!)
        case "unpair": return .unpair
        default: return .error(code: a["code"] ?? "")
        }
    }
    static func fromDesktop(_ m: DesktopMessage) -> Wire {
        switch m {
        case .helloAck(let app, let n): return Wire(t: "hello_ack", a: ["app": app, "name": n])
        case .pairAccept(let p): return Wire(t: "pair_accept", a: ["desktop_id": p.desktopId.hex, "name": p.name, "psk_lt": p.pskLT.hex, "k_disc": p.kDisc.hex])
        case .pairReject(let r): return Wire(t: "pair_reject", a: ["reason": r])
        case .pending(let rs): return Wire(t: "pending", reqs: rs.map { ["rid": $0.rid.hex, "desktop": $0.desktop, "browser": $0.browser, "account": $0.account, "ttl_ms": String($0.ttlMs), "slot_id": $0.slotId.hex, "e_pub": $0.ePub.hex] })
        case .result(let rid, let s): return Wire(t: "result", a: ["rid": rid.hex, "status": s])
        case .error(let c): return Wire(t: "error", a: ["code": c])
        }
    }
    func toDesktop() -> DesktopMessage {
        switch t {
        case "hello_ack": return .helloAck(app: a["app"]!, name: a["name"]!)
        case "pair_accept": return .pairAccept(PairAccept(desktopId: Data(hex: a["desktop_id"]!)!, name: a["name"]!, pskLT: Data(hex: a["psk_lt"]!)!, kDisc: Data(hex: a["k_disc"]!)!))
        case "pair_reject": return .pairReject(reason: a["reason"]!)
        case "pending": return .pending(reqs.map { UnlockRequest(rid: Data(hex: $0["rid"]!)!, desktop: $0["desktop"]!, browser: $0["browser"]!, account: $0["account"]!, ttlMs: UInt32($0["ttl_ms"]!)!, slotId: Data(hex: $0["slot_id"]!)!, ePub: Data(hex: $0["e_pub"]!)!) })
        case "result": return .result(rid: Data(hex: a["rid"]!)!, status: a["status"]!)
        default: return .error(code: a["code"] ?? "")
        }
    }
}

/// The "Mac" side in tests: speaks FakeProtoBackend over MemoryFrameTransport.
final class FakeDesktop {
    let t: FrameTransport
    init(_ t: FrameTransport) { self.t = t }
    func handshake() async throws { _ = try await t.receive(); try await t.send(m2) }
    func recv() async throws -> PhoneMessage { try JSONDecoder().decode(Wire.self, from: try await t.receive()).toPhone() }
    func send(_ m: DesktopMessage) async throws { try await t.send(try JSONEncoder().encode(Wire.fromDesktop(m))) }
}
