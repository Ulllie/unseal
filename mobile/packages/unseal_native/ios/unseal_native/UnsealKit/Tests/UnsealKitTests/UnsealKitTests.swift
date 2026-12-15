import Testing
import Foundation
import CryptoKit
import LocalAuthentication
import Network
@testable import UnsealKit

@Suite struct UnsealKitTests {
    @Test func testFramingEncoding() throws {
        let f = try Framing.encode(Data([1, 2, 3]))
        #expect(Array(f) == [0, 3, 1, 2, 3])
        #expect(throws: (any Error).self) { try Framing.encode(Data(count: 65_536)) }
        #expect(try Framing.encode(Data(count: 65_535)).prefix(2) == Data([0xff, 0xff]))
    }

    @Test func testTCPFramingLoopback() async throws {
        let listener = try NWListener(using: .tcp, on: .any)
        let got = Locked<Data>(Data())
        let ready = Locked<Bool>(false)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.set(true) } }
        listener.newConnectionHandler = { c in
            c.start(queue: .global())
            // read the raw stream, check the u16 BE length, send back a frame with other contents
            c.receive(minimumIncompleteLength: 2 + 5, maximumLength: 2 + 5) { d, _, _, _ in
                got.set(d ?? Data())
                c.send(content: Data([0, 2, 9, 8]), completion: .contentProcessed { _ in })
            }
        }
        listener.start(queue: .global())
        for _ in 0..<60 where !ready.get() { try await Task.sleep(nanoseconds: 50_000_000) }
        let port = listener.port!.rawValue
        let t = try TCPFrameTransport(host: "127.0.0.1", port: port)
        try await t.connect()
        try await t.send(Data("hello".utf8))
        let r = try await t.receive()
        #expect(r == Data([9, 8]))
        #expect(got.get() == Data([0, 5]) + Data("hello".utf8))
        t.close(); listener.cancel()
    }

    @Test func testConnectTimeoutOrRefused() async throws {
        let t = try TCPFrameTransport(host: "127.0.0.1", port: 1)
        do { try await t.connect(timeout: 3); Issue.record() } catch { /* ok */ }
    }

    #if DEBUG
    @Test func testSoftwareECDHMatchesIndependentComputation() async throws {
        let p = SoftwareUnlockKeyProvider()
        let (blob, pub) = try p.createKey()
        #expect(pub.count == 65); #expect(pub[0] == 0x04)
        let e = P256.KeyAgreement.PrivateKey()
        let zp = try await p.sharedSecret(blob: blob, peerPublicKey: e.publicKey.x963Representation, reason: "t")
        let expected = try e.sharedSecretFromKeyAgreement(with: P256.KeyAgreement.PublicKey(x963Representation: pub))
            .withUnsafeBytes { Data($0) }
        #expect(zp.count == 32)
        #expect(zp == expected)
    }
    #endif

    @Test func testWipe() {
        var d = Data([1, 2, 3, 4]); d.wipe()
        #expect(d == Data(count: 4))
    }

    @Test func testCountdown() {
        let t0 = ContinuousClock.now
        let r = UnlockRequest(rid: Data(count: 16), desktop: "M", browser: "Chrome", account: "a@b", ttlMs: 50_000, slotId: Data(count: 16), ePub: Data(count: 65), receivedAt: t0)
        #expect(r.remainingSeconds(at: t0) == 50)
        #expect(r.remainingSeconds(at: t0 + .seconds(49)) == 1)
        #expect(r.remainingSeconds(at: t0 + .seconds(60)) == 0)
    }

    @Test func testMemoryStoreRoundTripAndJSON() throws {
        let s = MemoryPairingStore()
        let r = sampleRecord()
        try s.save(r)
        #expect(try s.all() == [r])
        let back = try JSONDecoder().decode(PairingRecord.self, from: JSONEncoder().encode(r))
        #expect(back == r)
        try s.delete(desktopId: r.desktopId)
        #expect(try s.all().isEmpty)
    }

    @Test func testKeychainStoreRoundTrip() throws {
        let s = KeychainPairingStore(service: "app.unseal.test.\(UUID().uuidString)")
        let r = sampleRecord()
        do { try s.save(r) } catch UnsealError.keychain(let st) {
            print("SKIP: ", "the Keychain is not available here (OSStatus \(st))"); return
        }
        defer { try? s.delete(desktopId: r.desktopId) }
        #expect(try s.all() == [r])
    }

    // MARK: pairing flow (Fake backend)

    func makePairing(backend: FakeProtoBackend, store: PairingStore, desktop: MemoryFrameTransport) -> PairingSession {
        PairingSession(backend: backend, provider: SoftwareUnlockKeyProvider(), store: store, phoneName: "iPhone") { _ in desktop }
    }

    @Test func testPairingHappyPath() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let store = MemoryPairingStore()
        let backend = FakeProtoBackend()
        let ps = makePairing(backend: backend, store: store, desktop: phoneT)
        let mac = FakeDesktop(macT)
        let macTask = Task { () -> PhoneMessage in
            try await mac.handshake()
            guard case .hello = try await mac.recv() else { throw UnsealError.handshakeFailed }
            try await mac.send(.helloAck(app: "x", name: "Test Mac"))
            let req = try await mac.recv()
            guard case .pairConfirm = try await mac.recv() else { throw UnsealError.handshakeFailed }
            try await mac.send(.pairAccept(PairAccept(desktopId: backend.invite.desktopId, name: "Test Mac", pskLT: Data(repeating: 5, count: 32), kDisc: Data(repeating: 6, count: 32))))
            return req
        }
        let sas = try await ps.start(uri: "unseal://pair/v1#x")
        #expect(sas == "123 456")
        let rec = try await ps.confirm()
        #expect(rec.desktopName == "Test Mac")
        #expect(try store.all().count == 1)
        guard case .pairReq(_, let name, let pub) = try await macTask.value else { Issue.record(); return }
        #expect(name == "iPhone"); #expect(pub == rec.unlockPub)
        #expect(pub.count == 65)
    }

    @Test func testPairingExpiredQR() async throws {
        var b = FakeProtoBackend(); b.invite.expiresAt = 100
        let (p, _) = MemoryFrameTransport.pair()
        let ps = makePairing(backend: b, store: MemoryPairingStore(), desktop: p)
        do { _ = try await ps.start(uri: "unseal://x"); Issue.record() } catch { #expect((error as? UnsealError) == .qrExpired) }
    }

    @Test func testPairingMalformedQR() async throws {
        let (p, _) = MemoryFrameTransport.pair()
        let ps = makePairing(backend: FakeProtoBackend(), store: MemoryPairingStore(), desktop: p)
        do { _ = try await ps.start(uri: "https://x"); Issue.record() } catch { #expect((error as? UnsealError) == .qrMalformed) }
    }

    @Test func testPairingRejected() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let store = MemoryPairingStore()
        let ps = makePairing(backend: FakeProtoBackend(), store: store, desktop: phoneT)
        let mac = FakeDesktop(macT)
        Task {
            try await mac.handshake(); _ = try await mac.recv()
            try await mac.send(.helloAck(app: "x", name: "M")); _ = try await mac.recv(); _ = try await mac.recv()
            try await mac.send(.pairReject(reason: "user_rejected"))
        }
        _ = try await ps.start(uri: "unseal://x")
        do { _ = try await ps.confirm(); Issue.record() } catch { #expect((error as? UnsealError) == .pairRejected("user_rejected")) }
        #expect(try store.all().isEmpty)
    }

    /// The Mac ends the handshake and says nothing more.
    @Test func testPairingDoesNotWaitForeverForTheHello() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let ps = makePairing(backend: FakeProtoBackend(), store: MemoryPairingStore(), desktop: phoneT)
        let mac = FakeDesktop(macT)
        Task { try await mac.handshake() }
        let watchdog = Task { try await Task.sleep(for: .seconds(6)); macT.close() }
        do { _ = try await ps.start(uri: "unseal://x"); Issue.record() } catch { #expect((error as? UnsealError) == .timeout("hello")) }
        watchdog.cancel()
        #expect(await ps.state == .failed)
        await #expect(throws: UnsealError.connectionClosed) { try await phoneT.send(Data()) }
    }

    // MARK: session

    @Test func testSessionApproveSendsShare() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let backend = FakeProtoBackend()
        let provider = SoftwareUnlockKeyProvider()
        let (blob, pub) = try provider.createKey()
        var rec = sampleRecord(); rec.unlockKeyBlob = blob; rec.unlockPub = pub
        let e = P256.KeyAgreement.PrivateKey()
        let ePub = e.publicKey.x963Representation
        let req = UnlockRequest(rid: Data(repeating: 9, count: 16), desktop: "Mac", browser: "Chrome", account: "a@b", ttlMs: 50_000, slotId: Data(repeating: 4, count: 16), ePub: ePub)
        let mac = FakeDesktop(macT)
        let macTask = Task { () -> PhoneMessage in
            try await mac.handshake(); _ = try await mac.recv()
            try await mac.send(.helloAck(app: "x", name: "Mac"))
            guard case .getPending = try await mac.recv() else { throw UnsealError.handshakeFailed }
            try await mac.send(.pending([req]))
            let m = try await mac.recv()
            try await mac.send(.result(rid: req.rid, status: "ok"))
            return m
        }
        let s = DesktopSession(record: rec, backend: backend)
        try await s.open(transport: phoneT)
        var got: UnlockRequest?
        for await ev in s.events { if case .pending(let r) = ev { got = r.first; break } }
        #expect(got?.rid == req.rid)
        try await s.approve(got!, provider: provider)
        guard case .approve(let rid, let share) = try await macTask.value else { Issue.record(); return }
        #expect(rid == req.rid)
        // The Mac computes the same share from the other side of the ECDH.
        let zp = try e.sharedSecretFromKeyAgreement(with: P256.KeyAgreement.PublicKey(x963Representation: pub)).withUnsafeBytes { Data($0) }
        let expected = try backend.phoneShare(zp: zp, slotId: req.slotId, desktopId: rec.desktopId, phoneId: rec.phoneId, unlockPub: pub, ePub: ePub)
        #expect(share == expected)
        await s.close()
    }

    @Test func testUnconfirmedMacNeverSuggestsRepairing() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        var b = FakeProtoBackend(); b.failHandshakeRead = true
        let mac = FakeDesktop(macT)
        Task { try await mac.handshake() }
        let s = DesktopSession(record: sampleRecord(), backend: b)
        do { try await s.open(transport: phoneT); Issue.record() } catch {
            #expect(error as? UnsealError == .macUnconfirmed)
            #expect(!(error as! UnsealError).suggestsRepairing)
        }
    }

    @Test func testSessionClosedBeforeHandshakeIsUnconfirmed() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        Task { _ = try await macT.receive(); macT.close() }
        let s = DesktopSession(record: sampleRecord(), backend: FakeProtoBackend())
        do { try await s.open(transport: phoneT); Issue.record() } catch { #expect((error as? UnsealError) == .macUnconfirmed) }
    }

    /// Anyone can send an unencrypted refusal, only the Mac an encrypted one.
    @Test func testOnlyTheMacItselfCanSayItForgotThePhone() async throws {
        let refusal = try JSONEncoder().encode(Wire(t: "error", a: ["code": "unpaired"]))
        #expect(refusal.count < 48)
        let (phoneT, macT) = MemoryFrameTransport.pair()
        Task { _ = try await macT.receive(); try await macT.send(refusal) }
        do { try await DesktopSession(record: sampleRecord(), backend: FakeProtoBackend()).open(transport: phoneT); Issue.record() }
        catch { #expect((error as? UnsealError) == .macUnconfirmed) }

        let (phone2, mac2) = MemoryFrameTransport.pair()
        let mac = FakeDesktop(mac2)
        Task { try await mac.handshake(); _ = try await mac.recv(); try await mac.send(.error(code: "unknown_phone")) }
        do { try await DesktopSession(record: sampleRecord(), backend: FakeProtoBackend()).open(transport: phone2); Issue.record() }
        catch { #expect((error as? UnsealError) == .macForgotPhone) }
    }

    @Test func testBiometryErrors() {
        func la(_ c: LAError.Code) -> NSError { NSError(domain: LAError.errorDomain, code: c.rawValue) }
        func os(_ s: OSStatus) -> NSError { NSError(domain: NSOSStatusErrorDomain, code: Int(s)) }
        typealias P = SecureEnclaveUnlockKeyProvider
        #expect(P.unavailable(la(.biometryLockout)) == .biometryLockedOut)
        #expect(P.unavailable(la(.biometryNotAvailable)) == .biometryUnavailable)
        #expect(P.unavailable(la(.biometryNotEnrolled)) == .unlockKeyInvalidated)
        #expect(P.map(la(.userCancel)) == .biometryCancelled)
        #expect(P.map(la(.biometryLockout)) == .biometryLockedOut)
        #expect(P.map(os(errSecUserCanceled)) == .biometryCancelled)
        #expect(P.map(os(errSecInteractionNotAllowed)) == .biometryUnavailable)
        #expect(P.map(os(errSecAuthFailed)) == .unlockKeyInvalidated)
    }

    @Test func testNamesFromTheMacAreOneCleanLine() {
        #expect(cleanText("Chrome\n\u{202E}evil\u{200B}", max: 60, fallback: "x") == "Chromeevil")
        #expect(cleanText("\u{200F}\n ", max: 60, fallback: "x") == "x")
        #expect(cleanText(String(repeating: "a", count: 500), max: 60, fallback: "x").count == 60)
        #expect(cleanText("Мой Mac 💻", max: 60, fallback: "x") == "Мой Mac 💻")
    }

    /// False advertisements with the tag of the Mac do not hide the real one, and a false session does not replace it.
    @Test func testFalseAnnouncementsDoNotHideTheMac() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let silent = Locked<[MemoryFrameTransport]>([])
        let m = RequestsMonitor(backend: FakeProtoBackend(), records: [sampleRecord()]) { ep in
            if case .service(let name, _, _, _) = ep, name == "mac" { return phoneT }
            let (a, b) = MemoryFrameTransport.pair()
            silent.set(silent.get() + [b])
            return a
        }
        let mac = FakeDesktop(macT)
        Task {
            try await mac.handshake(); _ = try await mac.recv()
            try await mac.send(.helloAck(app: "x", name: "Mac"))
        }
        let tag = sampleRecord().kDisc.prefix(8).hex
        let svc = { (n: String) in DiscoveredService(name: n, endpoint: .service(name: n, type: "_unseal._tcp", domain: "local.", interface: nil), txt: ["t": tag]) }
        let t0 = ContinuousClock.now
        for i in 0..<5 { Task { await m.consider(svc("fake\(i)")) } }
        try await Task.sleep(for: .milliseconds(100))
        await m.consider(svc("mac"))
        #expect(await m.session(for: sampleRecord().desktopId) != nil)
        #expect(ContinuousClock.now - t0 < .seconds(2))
        let s = await m.session(for: sampleRecord().desktopId)
        await m.consider(svc("fake9"))
        #expect(await m.session(for: sampleRecord().desktopId) === s)
        await m.stop()
    }

    @Test func testPairingAgainIsNoticed() async throws {
        for (key, expected) in [(UInt8(2), PairingSession.Known.sameKey(name: "Mac")), (UInt8(99), .otherKey(name: "Mac"))] {
            let store = MemoryPairingStore()
            var old = sampleRecord(); old.desktopStaticPub = Data(repeating: key, count: 32)
            try store.save(old)
            let (phoneT, macT) = MemoryFrameTransport.pair()
            let ps = makePairing(backend: FakeProtoBackend(), store: store, desktop: phoneT)
            let mac = FakeDesktop(macT)
            Task { try await mac.handshake(); _ = try await mac.recv(); try await mac.send(.helloAck(app: "x", name: "M")) }
            _ = try await ps.start(uri: "unseal://x")
            #expect(await ps.known == expected)
            await ps.cancel()
            #expect(try store.all() == [old], "cancelling keeps the previous record")
        }
    }

    func sampleRecord() -> PairingRecord {
        PairingRecord(desktopId: Data(repeating: 1, count: 16), desktopName: "Mac", desktopStaticPub: Data(repeating: 2, count: 32),
                      phoneId: Data(repeating: 3, count: 16), pStaticPriv: Data(repeating: 4, count: 32), pStaticPub: Data(repeating: 5, count: 32),
                      unlockKeyBlob: Data(repeating: 6, count: 32), unlockPub: Data([4]) + Data(repeating: 7, count: 64),
                      pskLT: Data(repeating: 8, count: 32), kDisc: Data(repeating: 9, count: 32), pairedAt: Date(timeIntervalSince1970: 1_700_000_000), softwareKey: true)
    }
}

final class Locked<T>: @unchecked Sendable {
    private var v: T; private let l = NSLock()
    init(_ v: T) { self.v = v }
    func set(_ n: T) { l.lock(); v = n; l.unlock() }
    func get() -> T { l.lock(); defer { l.unlock() }; return v }
}
