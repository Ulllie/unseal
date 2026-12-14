#if DEBUG
import Testing
import Foundation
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
}
#endif
