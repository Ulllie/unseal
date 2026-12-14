package app.unseal.unseal_native

import android.content.Context
import android.net.ConnectivityManager
import android.net.InetAddresses
import android.net.Network
import android.net.NetworkCapabilities
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import app.unseal.kit.DiscoveredService
import app.unseal.kit.FrameTransport
import app.unseal.kit.LocalNetwork
import app.unseal.kit.TcpFrameTransport
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.net.Socket
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.callbackFlow

/** Wi-Fi (or a cable), even when the phone prefers mobile data because this Wi-Fi has no internet. */
internal class WifiNetwork(private val context: Context) : LocalNetwork {
    private val connectivity = context.getSystemService(ConnectivityManager::class.java)
    private val nsd = context.getSystemService(NsdManager::class.java)

    private fun network(): Network? {
        fun local(n: Network?): Boolean {
            val c = connectivity.getNetworkCapabilities(n) ?: return false
            return !c.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                (c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
        }
        connectivity.activeNetwork?.takeIf(::local)?.let { return it }
        @Suppress("DEPRECATION")
        return connectivity.allNetworks.firstOrNull(::local)
    }

    override suspend fun connect(address: InetAddress, port: Int): FrameTransport {
        val network = network()
        return TcpFrameTransport.connect(address, port) { network?.socketFactory?.createSocket() ?: Socket() }
    }

    override fun parseAddress(text: String): InetAddress? {
        val address = try { InetAddresses.parseNumericAddress(text.substringBefore('%')) } catch (_: IllegalArgumentException) { return null }
        if (address !is Inet6Address || !address.isLinkLocalAddress) return address
        val name = network()?.let { connectivity.getLinkProperties(it)?.interfaceName } ?: return null
        return Inet6Address.getByAddress(null, address.address, NetworkInterface.getByName(name) ?: return null)
    }

    override fun services(): Flow<DiscoveredService> = callbackFlow {
        val executor = context.mainExecutor
        val watched = mutableMapOf<String, NsdManager.ServiceInfoCallback>()

        fun forget(name: String) {
            val callback = watched.remove(name) ?: return
            try { nsd.unregisterServiceInfoCallback(callback) } catch (_: IllegalArgumentException) { }
        }

        val discovery = object : NsdManager.DiscoveryListener {
            override fun onServiceFound(found: NsdServiceInfo) {
                val name = found.serviceName
                // Anyone can advertise any number of services.
                if (name in watched || watched.size >= MAX_SERVICES) return
                val callback = object : NsdManager.ServiceInfoCallback {
                    override fun onServiceUpdated(info: NsdServiceInfo) {
                        val txt = info.attributes.mapValues { (_, v) -> v?.decodeToString().orEmpty() }
                        // IPv4 first: a link-local address of another interface only costs time.
                        trySend(DiscoveredService(name, info.hostAddresses.sortedBy { it !is Inet4Address }, info.port, txt))
                    }

                    override fun onServiceInfoCallbackRegistrationFailed(code: Int) { watched.remove(name) }
                    override fun onServiceLost() = Unit
                    override fun onServiceInfoCallbackUnregistered() = Unit
                }
                watched[name] = callback
                nsd.registerServiceInfoCallback(found, executor, callback)
            }

            override fun onServiceLost(lost: NsdServiceInfo) = forget(lost.serviceName)
            override fun onStartDiscoveryFailed(type: String, code: Int) { close() }
            override fun onDiscoveryStarted(type: String) = Unit
            override fun onDiscoveryStopped(type: String) = Unit
            override fun onStopDiscoveryFailed(type: String, code: Int) = Unit
        }
        nsd.discoverServices(TYPE, NsdManager.PROTOCOL_DNS_SD, null as Network?, executor, discovery)
        awaitClose {
            try { nsd.stopServiceDiscovery(discovery) } catch (_: IllegalArgumentException) { }
            watched.keys.toList().forEach(::forget)
        }
    }

    private companion object {
        const val TYPE = "_unseal._tcp"
        const val MAX_SERVICES = 32
    }
}
