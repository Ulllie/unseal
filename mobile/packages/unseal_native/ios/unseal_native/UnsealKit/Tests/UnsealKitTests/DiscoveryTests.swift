import Testing
import Foundation
import Network
@testable import UnsealKit

/// Real mDNS on this host: NWListener advertises _unseal._tcp with TXT, Discovery finds it, TCPFrameTransport connects.
@Suite struct DiscoveryTests {
    @Test func advertiseBrowseConnect() async throws {
        let listener = try NWListener(using: .tcp)
        let name = "t" + String(UInt32.random(in: 0...UInt32.max), radix: 16)
        var txt = NWTXTRecord(); txt["v"] = "1"; txt["t"] = "0123456789abcdef"
        listener.service = NWListener.Service(name: name, type: "_unseal._tcp", txtRecord: txt)
        let accepted = Locked<Bool>(false)
        listener.newConnectionHandler = { c in
            c.start(queue: .global())
            c.receive(minimumIncompleteLength: 3, maximumLength: 3) { d, _, _, _ in
                accepted.set(d == Data([0, 1, 7]))
                c.send(content: Data([0, 1, 9]), completion: .contentProcessed { _ in })
            }
        }
        listener.start(queue: .global())
        defer { listener.cancel() }
        let d = Discovery(); defer { d.stop() }
        let found: DiscoveredService? = try? await withTimeout(8, "mdns") {
            for await s in d.start() where s.name == name { return s }
            return nil
        }
        guard let svc = found else { Issue.record("mDNS service not found in 8 s (local network or permissions?)"); return }
        #expect(svc.txt["v"] == "1"); #expect(svc.txt["t"] == "0123456789abcdef")
        let t = TCPFrameTransport(endpoint: svc.endpoint)
        try await t.connect()
        try await t.send(Data([7]))
        #expect(try await t.receive() == Data([9]))
        #expect(accepted.get())
        t.close()
    }
}
