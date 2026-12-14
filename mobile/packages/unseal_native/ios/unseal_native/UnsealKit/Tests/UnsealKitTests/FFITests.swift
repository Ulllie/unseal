import Testing
import Foundation
import CryptoKit
@testable import UnsealKit
import UnsealFFIBackend
import UnsealProtoFFI

/// Tests against the REAL unseal-proto (Rust through UniFFI): the desktop vectors and end-to-end Noise.
@Suite struct FFITests {
    let backend = UnsealProtoFFIBackend()

    static var vectors: [String: Any] {
        // The same file that the Rust and Kotlin tests read: <repository>/protocol/testvectors.json.
        var root = URL(fileURLWithPath: #filePath)
        for _ in 0..<9 { root.deleteLastPathComponent() }
        let url = root.appendingPathComponent("protocol/testvectors.json")
        return try! JSONSerialization.jsonObject(with: Data(contentsOf: url)) as! [String: Any]
    }
    func h(_ s: String) -> Data { Data(hex: s)! }

    @Test func qrVector() throws {
        let q = Self.vectors["qr"] as! [String: Any]
        let inv = try backend.parseInvite(q["encoded"] as! String)
        #expect(inv.desktopId == h(q["desktop_id"] as! String))
        #expect(inv.desktopStaticPub == h(q["d_static_pub"] as! String))
        #expect(inv.pskQR == h(q["psk_qr"] as! String))
        #expect(inv.addresses == ["192.168.1.10", "fe80::1%en0"])
        #expect(inv.port == 51234); #expect(inv.expiresAt == 1_800_000_120); #expect(inv.desktopName == "Test Mac")
        #expect(throws: UnsealError.qrMalformed) { try backend.parseInvite("unseal://pair/v1#!!!") }
    }

    @Test func sasVectors() throws {
        for v in Self.vectors["sas"] as! [[String: Any]] {
            #expect(try backend.sas(handshakeHash: h(v["handshake_hash"] as! String)) == (v["sas"] as! String))
        }
    }

    @Test func discTagVectors() {
        let d = Self.vectors["disc_tags"] as! [String: Any]
        let k = h(d["k_disc"] as! String), t = UInt64(d["unix_seconds"] as! Int)
        for tag in d["accepted_windows"] as! [String] { #expect(backend.matchesSessionTag(kDisc: k, tagHex: tag, unixSeconds: t)) }
        #expect(!backend.matchesSessionTag(kDisc: k, tagHex: "0000000000000000", unixSeconds: t))
        #expect(backend.matchesPairTag(pskQR: h(d["psk_qr"] as! String), tagHex: d["pair_tag"] as! String))
    }

    #if DEBUG
    /// CryptoKit ECDH + phone_share from Rust == the desktop vector (P-256 X coordinate into HKDF).
    @Test func phoneShareVector() async throws {
        let v = Self.vectors["phone_share"] as! [String: Any]
        let key = try P256.KeyAgreement.PrivateKey(rawRepresentation: h(v["p_unlock_private_scalar"] as! String))
        #expect(key.publicKey.x963Representation == h(v["p_unlock_pub"] as! String))
        let zp = try await SoftwareUnlockKeyProvider().sharedSecret(blob: key.rawRepresentation, peerPublicKey: h(v["e_pub"] as! String), reason: "t")
        #expect(zp == h(v["z_p"] as! String))
        let share = try backend.phoneShare(zp: zp, slotId: h(v["slot_id"] as! String), desktopId: h(v["desktop_id"] as! String),
                                           phoneId: h(v["phone_id"] as! String), unlockPub: h(v["p_unlock_pub"] as! String), ePub: h(v["e_pub"] as! String))
        #expect(share == h(v["share"] as! String))
    }
    #endif

    // MARK: end to end: the Swift phone (UnsealKit) and a Rust responder (NoiseSession.newResponder) in memory

    final class RustDesktop: @unchecked Sendable {
        let t: FrameTransport; let s: NoiseSession
        init(_ t: FrameTransport, mode: NoiseMode, priv: Data, psk: Data) throws {
            self.t = t; s = try NoiseSession.newResponder(mode: mode, localPrivate: priv, psk: psk)
        }
        func handshake(expectPeer: Data? = nil) async throws {
            try s.readHandshake(msg: try await t.receive())
            if let e = expectPeer, s.remoteStaticPublic() != e { t.close(); throw UnsealError.handshakeFailed }
            try await t.send(try s.writeHandshake())
        }
        func recv() async throws -> UnsealProtoFFI.Message { try s.openMessage(ciphertext: try await t.receive()) }
        func send(_ m: UnsealProtoFFI.Message) async throws { try await t.send(try s.sealMessage(msg: m)) }
    }

    @Test func endToEndPairingAndUnlock() async throws {
        let dKeys = generateStaticKeypair()
        let dId = randomBytes(n: 16), pskQR = randomBytes(n: 32)
        let q = QrPayload(desktopId: dId, dStaticPub: dKeys.publicKey, pskQr: pskQR, addrs: ["127.0.0.1"], port: 1,
                          exp: UInt64(Date().timeIntervalSince1970) + 120, name: "E2E Mac")
        let uri = try qrEncode(p: q)

        // --- pairing
        let (pT, dT) = MemoryFrameTransport.pair()
        let store = MemoryPairingStore()
        let provider = SoftwareUnlockKeyProvider()
        let ps = PairingSession(backend: backend, provider: provider, store: store, phoneName: "Test iPhone") { _ in pT }
        let pskLT = randomBytes(n: 32), kDisc = randomBytes(n: 32)
        let desktop = try RustDesktop(dT, mode: .pair, priv: dKeys.privateKey, psk: pskQR)
        let desktopSAS = Locked<String>("")
        let dTask = Task { () -> (Data, Data) in
            try await desktop.handshake()
            desktopSAS.set(try desktop.s.sas())
            guard case .hello(let proto, _, let platform) = try await desktop.recv() else { throw UnsealError.handshakeFailed }
            #expect(proto == 1); #expect(platform == "ios")
            try await desktop.send(.helloAck(proto: 1, app: "d", name: "E2E Mac"))
            guard case .pairReq(let phoneId, _, let pUnlock) = try await desktop.recv() else { throw UnsealError.handshakeFailed }
            guard case .pairConfirm = try await desktop.recv() else { throw UnsealError.handshakeFailed }
            try await desktop.send(.pairAccept(desktopId: dId, name: "E2E Mac", pskLt: pskLT, kDisc: kDisc))
            _ = phoneId
            return (phoneId, pUnlock)
        }
        let sas = try await ps.start(uri: uri)
        #expect(sas == desktopSAS.get()); #expect(sas.count == 7)
        let rec = try await ps.confirm()
        let (phoneId, pUnlockPub) = try await dTask.value
        #expect(rec.phoneId == phoneId); #expect(rec.unlockPub == pUnlockPub)

        // --- session and approve
        let (sT, sdT) = MemoryFrameTransport.pair()
        let sd = try RustDesktop(sdT, mode: .session, priv: dKeys.privateKey, psk: pskLT)
        let ePriv = P256.KeyAgreement.PrivateKey()
        let ePub = ePriv.publicKey.x963Representation
        let slot = randomBytes(n: 16), rid = randomBytes(n: 16)
        let sTask = Task { () -> UnsealProtoFFI.Message in
            try await sd.handshake(expectPeer: rec.pStaticPub)
            _ = try await sd.recv()
            try await sd.send(.helloAck(proto: 1, app: "d", name: "E2E Mac"))
            guard case .getPending = try await sd.recv() else { throw UnsealError.handshakeFailed }
            try await sd.send(.pending(reqs: [PendingRequest(rid: rid, kind: "unlock", desktop: "E2E Mac", browser: "Chrome", account: "me@x", ttlMs: 50_000, slotId: slot, ePub: ePub)]))
            let m = try await sd.recv()
            try await sd.send(.result(rid: rid, status: "ok"))
            return m
        }
        let session = DesktopSession(record: rec, backend: backend)
        try await session.open(transport: sT)
        var req: UnlockRequest?
        for await ev in session.events { if case .pending(let r) = ev { req = r.first; break } }
        #expect(req?.account == "me@x"); #expect(req?.ttlMs == 50_000)
        try await session.approve(req!, provider: provider)
        guard case .approve(let r, let share) = try await sTask.value else { Issue.record("no approve"); return }
        #expect(r == rid)
        // desktop: Z_m' = ECDH(e_priv, P_unlock_pub) -> the same phone_share
        let zp = try ePriv.sharedSecretFromKeyAgreement(with: P256.KeyAgreement.PublicKey(x963Representation: rec.unlockPub)).withUnsafeBytes { Data($0) }
        #expect(share == (try phoneShare(zP: zp, slotId: slot, desktopId: dId, phoneId: rec.phoneId, pUnlockPub: rec.unlockPub, ePub: ePub)))
        for await ev in session.events { if case .result(_, let st) = ev { #expect(st == "ok"); break } }
        await session.close()
    }

    @Test func sessionWithWrongPinnedKeyIsRejected() async throws {
        // A Mac with another D_static: an initiator with a pinned key must not finish the handshake.
        let real = generateStaticKeypair(), fake = generateStaticKeypair()
        let psk = randomBytes(n: 32)
        let (pT, dT) = MemoryFrameTransport.pair()
        let desktop = try RustDesktop(dT, mode: .session, priv: fake.privateKey, psk: psk)
        Task { try? await desktop.handshake(); dT.close() }
        let me = generateStaticKeypair()
        var rec = FFITests.record(); rec.desktopStaticPub = real.publicKey; rec.pStaticPriv = me.privateKey; rec.pStaticPub = me.publicKey; rec.pskLT = psk
        let s = DesktopSession(record: rec, backend: backend)
        do { try await s.open(transport: pT); Issue.record("must fail") } catch {
            let e = error as? UnsealError
            #expect(e == .macUnconfirmed)
        }
    }

    static func record() -> PairingRecord {
        PairingRecord(desktopId: Data(repeating: 1, count: 16), desktopName: "Mac", desktopStaticPub: Data(repeating: 2, count: 32),
                      phoneId: Data(repeating: 3, count: 16), pStaticPriv: Data(repeating: 4, count: 32), pStaticPub: Data(repeating: 5, count: 32),
                      unlockKeyBlob: Data(repeating: 6, count: 32), unlockPub: Data([4]) + Data(repeating: 7, count: 64),
                      pskLT: Data(repeating: 8, count: 32), kDisc: Data(repeating: 9, count: 32), pairedAt: Date(), softwareKey: true)
    }
}

@Suite struct PreHandshakeErrorTests {
    let backend = UnsealProtoFFIBackend()
    func frame(_ code: String) throws -> Data { try encodeMessage(msg: .error(code: code)) }

    @Test func parsesSyntheticFrame() throws {
        let f = try frame("unknown_phone")
        #expect(f.count < 48)
        #expect(backend.decodePreHandshakeError(f) == "unknown_phone")
        #expect(backend.decodePreHandshakeError(Data(repeating: 0, count: 48)) == nil)
        #expect(backend.decodePreHandshakeError(Data([1, 2, 3])) == nil)
    }

    @Test func sessionUnknownPhoneIsHintOnlyAndStoreUntouched() async throws {
        let (pT, dT) = MemoryFrameTransport.pair()
        Task { _ = try await dT.receive(); try await dT.send(try frame("unknown_phone")); dT.close() }
        let store = MemoryPairingStore(); let rec = FFITests.record(); try store.save(rec)
        let s = DesktopSession(record: rec, backend: backend)
        do { try await s.open(transport: pT); Issue.record("must fail") } catch { #expect(error as? UnsealError == .macUnconfirmed) }
        #expect(try store.all().count == 1)
    }

    @Test func pairingCodes() async throws {
        for (code, expected) in [("pair_expired", UnsealError.qrExpired), ("pair_used", .pairRejected("used")), ("busy", .desktopError("busy"))] {
            let (pT, dT) = MemoryFrameTransport.pair()
            Task { _ = try await dT.receive(); try await dT.send(try frame(code)); dT.close() }
            do { _ = try await SecureChannel.handshake(transport: pT, backend: backend, context: .pair, psk: Data(count: 32),
                                                      localPriv: generateStaticKeypair().privateKey, remotePub: generateStaticKeypair().publicKey)
                Issue.record("must fail") } catch { #expect(error as? UnsealError == expected) }
        }
    }
}
