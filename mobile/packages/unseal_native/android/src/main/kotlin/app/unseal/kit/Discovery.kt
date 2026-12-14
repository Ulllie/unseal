package app.unseal.kit

import java.net.InetAddress
import kotlinx.coroutines.flow.Flow

/** An advertisement of `_unseal._tcp`. Anyone on the network can publish one. */
class DiscoveredService(val name: String, val addresses: List<InetAddress>, val port: Int, val txt: Map<String, String>)

/** The local network: finds Macs and connects to them. Replaced in tests. */
interface LocalNetwork {
    /** Found and updated services, until the collector is cancelled. */
    fun services(): Flow<DiscoveredService>

    suspend fun connect(address: InetAddress, port: Int): FrameTransport

    /** "fe80::1%en0" carries the name of the interface of the Mac, which means nothing here. */
    fun parseAddress(text: String): InetAddress?
}

internal suspend fun LocalNetwork.connect(s: DiscoveredService): FrameTransport {
    var last: UnsealError = UnsealError.ConnectFailed("нет адресов")
    for (a in s.addresses.take(4)) {
        try { return connect(a, s.port) } catch (e: UnsealError) { last = e }
    }
    throw last
}
