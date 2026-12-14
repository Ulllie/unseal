import Foundation
import Network

public enum Connector {
    /// Addresses from the QR code first, then mDNS (the `p=` tag derived from psk_qr). 3 s per address.
    public static func connectForPairing(_ inv: PairingInvite, backend: ProtoBackend, mdnsTimeout: Double = 5) async throws -> FrameTransport {
        var lastErr: Error = UnsealError.connectFailed("нет адресов")
        for a in inv.addresses {
            let host = a   // "fe80::1%en0" is allowed
            do {
                let t = try TCPFrameTransport(host: host, port: inv.port)
                try await t.connect()
                return t
            } catch { lastErr = error }
        }
        // mDNS fallback
        let d = Discovery()
        defer { d.stop() }
        let found: NWEndpoint? = try? await withTimeout(mdnsTimeout, "mDNS") {
            for await s in d.start() {
                if let p = s.txt["p"], backend.matchesPairTag(pskQR: inv.pskQR, tagHex: p) { return s.endpoint }
            }
            return nil
        }
        if let ep = found {
            let t = TCPFrameTransport(endpoint: ep)
            try await t.connect()
            return t
        }
        throw lastErr
    }
}
