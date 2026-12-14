package app.unseal.kit

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ReceiveChannel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import uniffi.unseal_proto.NoiseMode

sealed interface SessionEvent {
    class Pending(val requests: List<UnlockRequest>) : SessionEvent
    class Result(val rid: String, val status: String) : SessionEvent
    class Closed(val error: UnsealError?) : SessionEvent
}

/** A session with one paired Mac. Keeps nothing on disk. Used from one thread, the one of [scope]. */
class DesktopSession(private val record: PairingRecord, private val scope: CoroutineScope) {
    private var channel: SecureChannel? = null
    private val jobs = mutableListOf<Job>()
    private val out = Channel<SessionEvent>(Channel.UNLIMITED)
    val events: ReceiveChannel<SessionEvent> get() = out

    suspend fun open(transport: FrameTransport) {
        val ch: SecureChannel
        try {
            ch = SecureChannel.handshake(transport, NoiseMode.SESSION, record.pskLT, record.pStaticPriv, record.desktopStaticPub)
            ch.send(PhoneMessage.Hello(APP_VERSION))
            val ack = within(3000, "hello") { ch.receive() }
            if (ack !is DesktopMessage.HelloAck) throw UnsealError.ProtocolViolation("expected hello_ack")
            ch.send(PhoneMessage.GetPending)
        } catch (e: Throwable) {
            transport.close()
            throw e
        }
        channel = ch
        jobs += scope.launch {
            try {
                while (true) handle(ch.receive())
            } catch (e: UnsealError) {
                finish(e)
            }
        }
        // The Mac closes an idle session after 30 s: a poll every 10 s keeps it alive until a request arrives.
        jobs += scope.launch {
            while (true) {
                delay(10_000)
                try { ch.send(PhoneMessage.GetPending) } catch (_: UnsealError) { }
            }
        }
    }

    private fun handle(m: DesktopMessage) {
        when (m) {
            is DesktopMessage.Pending -> out.trySend(SessionEvent.Pending(m.requests.take(20).distinctBy { it.id }.map { it.cleaned() }))
            is DesktopMessage.Result -> out.trySend(SessionEvent.Result(m.rid.hex, m.status))
            else -> Unit
        }
    }

    private fun finish(e: UnsealError?) {
        out.trySend(SessionEvent.Closed(e))
        out.close()
        channel?.close()
        jobs.forEach { it.cancel() }
    }

    /**
     * Approve: fingerprint → ECDH in the secure hardware → HKDF (in unseal-proto) → approve. Z_p and the share are wiped.
     * [onConfirmed]: the fingerprint was right and the share is about to leave.
     */
    suspend fun approve(req: UnlockRequest, provider: UnlockKeyProvider, onConfirmed: () -> Unit) {
        val ch = channel ?: throw UnsealError.ConnectionClosed
        val zp = provider.sharedSecret(record.unlockKey, req.ePub, "${req.account}\n${req.browser} на ${req.desktop}")
        val share = try { ProtoBackend.phoneShare(zp, req, record) } finally { zp.wipe() }
        try {
            currentCoroutineContext().ensureActive() // the request may have gone while the hardware was working
            onConfirmed()
            ch.send(PhoneMessage.Approve(req.rid, share))
        } finally {
            share.wipe()
        }
    }

    suspend fun deny(req: UnlockRequest) {
        channel?.send(PhoneMessage.Deny(req.rid))
    }

    /** Unpair started by the phone. Delivery errors are ignored: the local record is deleted anyway. */
    suspend fun unpair() {
        try { channel?.send(PhoneMessage.Unpair) } catch (_: UnsealError) { }
    }

    fun close() = finish(null)
}

internal const val APP_VERSION = "0.1"
