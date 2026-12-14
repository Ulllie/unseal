package app.unseal.kit

import java.security.SecureRandom
import kotlinx.coroutines.flow.firstOrNull
import uniffi.unseal_proto.NoiseMode

/** Two-step pairing: [start] → show the SAS → [confirm] (→ record) or [cancel]. */
class PairingSession(
    private val provider: UnlockKeyProvider,
    private val store: PairingStore,
    private val phoneName: String,
    private val now: () -> Long = { System.currentTimeMillis() / 1000 },
    private val connect: suspend (PairingInvite) -> FrameTransport,
) {
    /** What is already stored for the Mac in this QR code. The new record will replace it. */
    sealed interface Known {
        data object No : Known
        data class SameKey(val name: String) : Known

        /** Same identifier, different key: either Unseal was set up again on the Mac, or it is someone else's computer. */
        data class OtherKey(val name: String) : Known
    }

    var known: Known = Known.No
        private set
    private var channel: SecureChannel? = null
    private var invite: PairingInvite? = null
    private var pStatic: StaticKeys? = null
    private var unlockKey: UnlockKey? = null
    private val phoneId = ByteArray(16).also { SecureRandom().nextBytes(it) }

    /** Returns the SAS "123 456". The user compares it with the Mac. */
    suspend fun start(uri: String): String = orFail {
        val inv = ProtoBackend.parseInvite(uri)
        invite = inv
        if (now() >= inv.expiresAt) throw UnsealError.QrExpired
        store.load().records.firstOrNull { it.id == inv.desktopId.hex }?.let { old ->
            known = if (old.desktopStaticPub.contentEquals(inv.desktopStaticPub)) Known.SameKey(old.desktopName) else Known.OtherKey(old.desktopName)
        }
        // Every pairing gets new keys, also when the same Mac is paired again.
        val ps = ProtoBackend.generateStaticKeys().also { pStatic = it }
        val uk = provider.createKey().also { unlockKey = it }

        val ch = SecureChannel.handshake(connect(inv), NoiseMode.PAIR, inv.pskQR, ps.priv, inv.desktopStaticPub)
        channel = ch
        ch.send(PhoneMessage.Hello(APP_VERSION))
        if (within(3000, "hello") { ch.receive() } !is DesktopMessage.HelloAck) throw UnsealError.ProtocolViolation("expected hello_ack")
        ch.send(PhoneMessage.PairReq(phoneId, phoneName, uk.publicKey))
        ProtoBackend.sas(ch.handshakeHash)
    }

    /** The user confirmed that the codes match. Waits for the confirmation on the Mac and saves the record. */
    suspend fun confirm(macTimeoutMs: Long = 120_000): PairingRecord = orFail {
        val ch = channel
        val inv = invite
        val ps = pStatic
        val uk = unlockKey
        if (ch == null || inv == null || ps == null || uk == null) throw UnsealError.ProtocolViolation("not started")
        ch.send(PhoneMessage.PairConfirm)
        when (val m = within(macTimeoutMs, "ожидание подтверждения на Mac") { ch.receive() }) {
            is DesktopMessage.Accepted -> {
                val acc = m.accept
                if (!acc.desktopId.contentEquals(inv.desktopId)) throw UnsealError.ProtocolViolation("desktop_id mismatch")
                val rec = PairingRecord(
                    inv.desktopId, cleanText(acc.name.ifEmpty { inv.desktopName }, 60, "Mac"), inv.desktopStaticPub, phoneId,
                    ps.priv.copyOf(), ps.pub, uk.name, uk.publicKey, acc.pskLT, acc.kDisc, now(), uk.level,
                )
                val old = store.load().records.firstOrNull { it.id == rec.id }
                store.save(rec)
                unlockKey = null // it belongs to the record now
                old?.let { provider.deleteKey(it.unlockKey) }
                end()
                rec
            }
            is DesktopMessage.PairReject -> throw UnsealError.PairRejected(m.reason)
            else -> throw UnsealError.ProtocolViolation("expected pair_accept")
        }
    }

    suspend fun cancel() {
        try { channel?.send(PhoneMessage.PairCancel) } catch (_: UnsealError) { } finally { end() }
    }

    private suspend fun <T> orFail(f: suspend () -> T): T = try {
        f()
    } catch (e: Throwable) {
        end()
        throw e
    }

    private fun end() {
        channel?.close()
        channel = null
        pStatic?.priv?.wipe()
        pStatic = null
        invite?.pskQR?.wipe()
        // Unlike the Secure Enclave, the Keystore keeps every key until it is told to delete it.
        unlockKey?.let { provider.deleteKey(it.name) }
        unlockKey = null
    }

    companion object {
        /** Addresses from the QR code first, then mDNS (the `p=` tag derived from psk_qr). 3 s per address. */
        suspend fun connect(net: LocalNetwork, inv: PairingInvite): FrameTransport {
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
}

