package app.unseal.kit

import kotlinx.coroutines.flow.firstOrNull

object Connector {
    /** Addresses from the QR code first, then mDNS (the `p=` tag derived from psk_qr). 3 s per address. */
    suspend fun connectForPairing(net: LocalNetwork, inv: PairingInvite): FrameTransport {
        var last: UnsealError = UnsealError.ConnectFailed("нет адресов")
        for (a in inv.addresses.take(8)) {
            val address = net.parseAddress(a) ?: continue
            try { return net.connect(address, inv.port) } catch (e: UnsealError) { last = e }
        }
        val found = try {
            within(5000, "mDNS") { net.services().firstOrNull { s -> s.txt["p"]?.let { ProtoBackend.matchesPairTag(inv.pskQR, it) } == true } }
        } catch (_: UnsealError.Timeout) { null }
        return net.connect(found ?: throw last)
    }
}
