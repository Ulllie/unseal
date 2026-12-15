#if DEBUG
import Testing
import Foundation
import CryptoKit
import Network
@testable import UnsealKit

/// The states of the main screen, driven by monitor events.
@MainActor @Suite struct AppControllerTests {
    let mac = Data(repeating: 1, count: 16), other = Data(repeating: 2, count: 16)

    func controller() throws -> AppController {
        let store = MemoryPairingStore()
        for id in [mac, other] {
            try store.save(PairingRecord(desktopId: id, desktopName: "Mac \(id[0])", desktopStaticPub: Data(), phoneId: Data(), pStaticPriv: Data(),
                                         pStaticPub: Data(), unlockKeyBlob: Data(), unlockPub: Data(), pskLT: Data(), kDisc: Data(),
                                         pairedAt: Date(timeIntervalSince1970: Double(id[0])), softwareKey: true))
        }
        return AppController(backend: FakeProtoBackend(), store: store) { SoftwareUnlockKeyProvider() }
    }

    func request(_ n: UInt8, ttlMs: UInt32 = 50_000) -> UnlockRequest {
        UnlockRequest(rid: Data(repeating: n, count: 16), desktop: "Mac", browser: "Chrome", account: "a@b", ttlMs: ttlMs,
                      slotId: Data(count: 16), ePub: Data(count: 65))
    }

    @Test func aNewRequestCannotBeConfirmedAtOnce() async throws {
        let c = try controller()
        c.handle(.requests(desktopId: mac, [request(1)]))
        guard case .requested(let item) = c.flow else { Issue.record(); return }
        #expect(c.requestCount == 1)
        c.approve(item)
        #expect(c.flow == .requested(item), "a touch from the previous screen is ignored")
        try await Task.sleep(for: .milliseconds(800))
        #expect(c.armed)
        c.approve(item)
        #expect(c.flow == .authenticating(item))
    }

    @Test func theRequestOnScreenStays() throws {
        let c = try controller()
        c.handle(.requests(desktopId: other, [request(2)]))
        c.handle(.requests(desktopId: mac, [request(1)]))
        #expect(c.flow.item?.request.rid == request(2).rid)
        #expect(c.shown(id: request(1).rid) == nil)
        c.deny(c.flow.item!)
        #expect(c.flow.item?.request.rid == request(1).rid)
    }

    @Test func anExpiredRequestGoesAway() async throws {
        let c = try controller()
        c.handle(.requests(desktopId: mac, [request(1, ttlMs: 200)]))
        #expect(c.flow.item != nil)
        try await Task.sleep(for: .milliseconds(800))
        #expect(c.flow == .idle)
    }

    @Test func onlyTheMacItselfCallsForPairingAgain() throws {
        let c = try controller()
        c.handle(.sessionClosed(desktopId: mac, .macUnconfirmed))
        #expect(c.flow == .idle); #expect(c.repairSuggested == nil)
        c.handle(.sessionClosed(desktopId: mac, .macForgotPhone))
        guard case .failure = c.flow else { Issue.record(); return }
        #expect(c.repairSuggested == mac)
    }

    @Test func changesAreReportedOncePerBatch() async throws {
        let c = try controller()
        var calls = 0
        c.onChange = { calls += 1 }
        c.handle(.requests(desktopId: mac, [request(1)]))
        try await Task.sleep(for: .milliseconds(100))
        #expect(calls == 1)
    }

    // MARK: with a Mac on the other end

    func until(_ what: () -> Bool, _ line: SourceLocation = #_sourceLocation) async throws {
        for _ in 0..<600 where !what() { try await Task.sleep(for: .milliseconds(5)) }
        try #require(what(), sourceLocation: line)
    }

    struct Connected { let c: AppController, desktop: FakeDesktop, item: PendingItem }

    /// A controller with an open session and the request 1 on screen, ready to be confirmed.
    func connected(_ keys: AskingKeys, ttlMs: UInt32 = 50_000, wrap: @escaping @Sendable (FrameTransport) -> FrameTransport = { $0 }) async throws -> Connected {
        let key = try keys.createKey()
        let rec = PairingRecord(desktopId: mac, desktopName: "Mac 1", desktopStaticPub: Data(), phoneId: Data(), pStaticPriv: Data(), pStaticPub: Data(),
                                unlockKeyBlob: key.blob, unlockPub: key.publicKey, pskLT: Data(), kDisc: Data(repeating: 9, count: 32),
                                pairedAt: Date(), softwareKey: true)
        let store = MemoryPairingStore()
        try store.save(rec)
        let c = AppController(backend: FakeProtoBackend(), store: store) { keys }
        c.providerFor = { _ in keys }
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let monitor = RequestsMonitor(backend: FakeProtoBackend(), records: [rec]) { _ in wrap(phoneT) }
        c.makeMonitor = { _, _ in monitor }
        c.startMonitoring()
        let desktop = FakeDesktop(macT)
        let greeting = Task {
            try await desktop.handshake(); _ = try await desktop.recv()
            try await desktop.send(.helloAck(app: "x", name: "Mac 1")); _ = try await desktop.recv()
        }
        await monitor.consider(DiscoveredService(name: "mac", endpoint: .service(name: "mac", type: "_unseal._tcp", domain: "local.", interface: nil),
                                                 txt: ["t": rec.kDisc.prefix(8).hex]))
        try await greeting.value
        var r = request(1, ttlMs: ttlMs)
        r.ePub = P256.KeyAgreement.PrivateKey().publicKey.x963Representation
        try await desktop.send(.pending([r]))
        try await until { c.armed }
        return Connected(c: c, desktop: desktop, item: try #require(c.flow.item))
    }

    func failureTitle(_ c: AppController) -> String? {
        if case .failure(let f) = c.flow { return f.title }
        return nil
    }

    /// The Mac answers before the phone has finished sending: that is an honest success.
    @Test func aQuickAnswerOfTheMacIsSuccess() async throws {
        let x = try await connected(AskingKeys()) { SlowSender($0) }
        x.c.approve(x.item)
        guard case .approve = try await x.desktop.recv() else { Issue.record(); return }
        #expect(x.c.successCount == 0)
        try await x.desktop.send(.result(rid: x.item.id, status: "ok"))
        try await until { x.c.flow == .success(x.item) }
        try await Task.sleep(for: .milliseconds(400))
        #expect(x.c.flow == .success(x.item)); #expect(x.c.successCount == 1); #expect(x.c.failureCount == 0)
        x.c.stopMonitoring()
    }

    /// The question of Face ID leaves the screen together with the request, and nothing is sent.
    func gone(ttlMs: UInt32 = 50_000, title: String?, _ leave: (Connected) async throws -> Void) async throws {
        let asked = Locked(false), cancelled = Locked(false), answer = Locked(false)
        let keys = AskingKeys {
            asked.set(true)
            // A face recognised at the last moment: the key answers even though the question was withdrawn.
            while !answer.get() {
                if Task.isCancelled { cancelled.set(true) }
                try? await Task.sleep(for: .milliseconds(5))
                await Task.yield()
            }
        }
        let x = try await connected(keys, ttlMs: ttlMs)
        x.c.approve(x.item)
        try await until { asked.get() }
        #expect(x.c.flow == .authenticating(x.item))
        try await leave(x)
        for _ in 0..<300 where !cancelled.get() { try await Task.sleep(for: .milliseconds(5)) }
        #expect(cancelled.get(), "Face ID is taken off the screen")
        #expect(failureTitle(x.c) == title)
        #expect(x.c.successCount == 0); #expect(!x.c.canRetry)
        let sent = Locked(false)
        Task { if case .approve = try await x.desktop.recv() { sent.set(true) } }
        answer.set(true)
        try await Task.sleep(for: .milliseconds(150))
        #expect(!sent.get(), "no share leaves the phone")
        #expect(failureTitle(x.c) == title, "a late answer of the key changes nothing")
        x.c.stopMonitoring()
    }

    @Test func okBeforeTheShareIsSentIsNoSuccess() async throws {
        try await gone(title: "Не удалось разблокировать") { x in
            try await x.desktop.send(.result(rid: x.item.id, status: "ok"))
        }
    }

    @Test func aRequestWithdrawnDuringFaceID() async throws {
        try await gone(title: "Запрос отменён") { try await $0.desktop.send(.pending([])) }
    }

    @Test func aRequestExpiredDuringFaceID() async throws {
        try await gone(ttlMs: 1_200, title: "Запрос истёк") { _ in }
    }

    @Test func leavingTheAppDuringFaceID() async throws {
        try await gone(title: nil) { $0.c.stopMonitoring() }
    }

    @Test func requestsOfAnotherMacDoNotDisturbFaceID() async throws {
        let asked = Locked(false)
        let x = try await connected(AskingKeys { asked.set(true); try await Task.sleep(for: .seconds(30)) })
        x.c.approve(x.item)
        try await until { asked.get() }
        x.c.handle(.requests(desktopId: other, []))
        #expect(x.c.flow == .authenticating(x.item))
        x.c.stopMonitoring()
    }

    @Test func cancellingFaceIDReturnsToTheRequest() async throws {
        let asked = Locked(false)
        let x = try await connected(AskingKeys { asked.set(true); throw UnsealError.biometryCancelled }, ttlMs: 1_800)
        x.c.approve(x.item)
        try await until { asked.get() && x.c.flow == .requested(x.item) }
        #expect(x.c.armed)
        try await until { x.c.flow == .idle }
        #expect(x.c.failureCount == 0, "a request that expires on screen goes away quietly")
        x.c.stopMonitoring()
    }

    @Test func aBrokenConnectionWhileSendingCanBeRetried() async throws {
        let x = try await connected(AskingKeys()) { BrokenSender($0) }
        x.c.approve(x.item)
        try await until { failureTitle(x.c) != nil }
        #expect(x.c.canRetry)
        x.c.stopMonitoring()
    }

    // MARK: pairing

    func pairingController(_ connect: @escaping @Sendable (Int) async throws -> FrameTransport) -> (AppController, Locked<Int>) {
        let c = AppController(backend: FakeProtoBackend(), store: MemoryPairingStore()) { SoftwareUnlockKeyProvider() }
        let calls = Locked(0)
        c.connectForPairing = { _, _ in
            calls.set(calls.get() + 1)
            return try await connect(calls.get())
        }
        return (c, calls)
    }

    nonisolated static func greetingMac() -> FrameTransport {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let desktop = FakeDesktop(macT)
        Task { try await desktop.handshake(); _ = try await desktop.recv(); try await desktop.send(.helloAck(app: "x", name: "M")); _ = try await desktop.recv() }
        return phoneT
    }

    func showsCode(_ c: AppController) -> Bool { if case .sas = c.pairUI { return true } else { return false } }

    @Test func aSecondCodeDoesNotDisturbThePairing() async throws {
        let (c, calls) = pairingController { _ in Self.greetingMac() }
        c.beginPairing(uri: "unseal://1")
        c.beginPairing(uri: "unseal://2")
        try await until { showsCode(c) }
        c.beginPairing(uri: "unseal://3")
        #expect(showsCode(c))
        try await Task.sleep(for: .milliseconds(100))
        #expect(calls.get() == 1)
        c.cancelPairing()
    }

    @Test func pairingCanBeRetriedAfterAFailure() async throws {
        for close in [true, false] {   // the interface closes the sheet first, which cancels
            let (c, _) = pairingController { n in
                if n == 1 { throw UnsealError.connectFailed("x") }
                return Self.greetingMac()
            }
            c.beginPairing(uri: "unseal://1")
            try await until { if case .failed = c.pairUI { return true } else { return false } }
            if close { c.cancelPairing(); #expect(c.pairUI == .idle) }
            c.beginPairing(uri: "unseal://2")
            try await until { showsCode(c) }
            c.cancelPairing()
        }
    }

    @Test func aCancelledPairingDoesNotTouchTheNextOne() async throws {
        for fails in [true, false] {
            let go = Locked(false), late = Locked(false)
            let (c, _) = pairingController { n in
                guard n == 1 else { return Self.greetingMac() }
                while !go.get() { try? await Task.sleep(for: .milliseconds(5)) }
                late.set(true)
                if fails { throw UnsealError.connectFailed("late") }
                return Self.greetingMac()
            }
            c.beginPairing(uri: "unseal://1")
            try await Task.sleep(for: .milliseconds(30))
            c.cancelPairing()
            go.set(true)
            try await until { late.get() }
            try await Task.sleep(for: .milliseconds(100))
            #expect(c.pairUI == .idle, "a late end of the cancelled pairing is not shown")
            c.beginPairing(uri: "unseal://2")
            try await until { showsCode(c) }
            c.cancelPairing()
        }
    }

    @Test func theCodesAreConfirmedOnce() async throws {
        let (phoneT, macT) = MemoryFrameTransport.pair()
        let desktop = FakeDesktop(macT)
        let greeting = Task {
            try await desktop.handshake(); _ = try await desktop.recv()
            try await desktop.send(.helloAck(app: "x", name: "M")); _ = try await desktop.recv()
        }
        let (c, _) = pairingController { _ in phoneT }
        c.beginPairing(uri: "unseal://1")
        c.confirmCodes()
        #expect(c.pairUI == .connecting, "there is no code to confirm yet")
        try await until { showsCode(c) }
        try await greeting.value
        let confirmed = Locked(0)
        Task { while case .pairConfirm = try await desktop.recv() { confirmed.set(confirmed.get() + 1) } }
        c.confirmCodes()
        c.confirmCodes()
        #expect(c.pairUI == .waitingMac)
        try await Task.sleep(for: .milliseconds(100))
        #expect(confirmed.get() == 1)
        c.cancelPairing()
    }

    // MARK: removal

    @Test func removingAMacEndsTheAdviceToPairAgain() async throws {
        let c = try controller()
        c.handle(.sessionClosed(desktopId: mac, .macForgotPhone))
        c.remove(c.records.first { $0.desktopId == other }!)
        try await until { c.records.count == 1 }
        #expect(c.repairSuggested == mac, "the advice is about another Mac")
        c.remove(c.records[0])
        try await until { c.records.isEmpty }
        #expect(c.repairSuggested == nil); #expect(c.banner == nil)
    }

    @Test func aFailedRemovalIsShown() async throws {
        let c = AppController(backend: FakeProtoBackend(), store: StuckStore(records: try controller().records)) { SoftwareUnlockKeyProvider() }
        c.remove(c.records[0])
        try await until { c.banner != nil }
        #expect(c.banner == UnsealError.keychain(-1).errorDescription)
        #expect(c.records.count == 2)
    }
}

/// Deletes nothing.
struct StuckStore: PairingStore {
    let records: [PairingRecord]
    func all() throws -> [PairingRecord] { records }
    func save(_ r: PairingRecord) throws {}
    func delete(desktopId: Data) throws { throw UnsealError.keychain(-1) }
}

/// Software keys with a question in front of them, in place of Face ID.
struct AskingKeys: UnlockKeyProvider {
    var ask: @Sendable () async throws -> Void = {}
    private let keys = SoftwareUnlockKeyProvider()
    init(_ ask: @escaping @Sendable () async throws -> Void = {}) { self.ask = ask }
    var isHardwareBacked: Bool { false }
    func createKey() throws -> (blob: Data, publicKey: Data) { try keys.createKey() }
    func sharedSecret(blob: Data, peerPublicKey: Data, reason: String) async throws -> Data {
        try await ask()
        return try await keys.sharedSecret(blob: blob, peerPublicKey: peerPublicKey, reason: reason)
    }
}

private func isApproval(_ frame: Data) -> Bool { (try? JSONDecoder().decode(Wire.self, from: frame))?.t == "approve" }

/// Delivers the share at once but reports it as sent only later.
final class SlowSender: FrameTransport {
    private let t: FrameTransport
    init(_ t: FrameTransport) { self.t = t }
    func send(_ frame: Data) async throws {
        try await t.send(frame)
        if isApproval(frame) { try? await Task.sleep(for: .milliseconds(300)) }
    }
    func receive() async throws -> Data { try await t.receive() }
    func close() { t.close() }
}

/// Fails to send the share.
final class BrokenSender: FrameTransport {
    private let t: FrameTransport
    init(_ t: FrameTransport) { self.t = t }
    func send(_ frame: Data) async throws {
        if isApproval(frame) { throw UnsealError.connectFailed("x") }
        try await t.send(frame)
    }
    func receive() async throws -> Data { try await t.receive() }
    func close() { t.close() }
}
#endif
