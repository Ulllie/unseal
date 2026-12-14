package app.unseal.kit

import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import uniffi.unseal_proto.NoiseMode
import uniffi.unseal_proto.NoiseSession
import uniffi.unseal_proto.ProtoException

/** The Noise channel: handshake plus CBOR messages on top of [FrameTransport]. */
class SecureChannel private constructor(private val transport: FrameTransport, private val noise: NoiseSession, val handshakeHash: ByteArray) {
    /** Packets are numbered: they must leave in the order in which they were encrypted. */
    private val sending = Mutex()

    suspend fun send(m: PhoneMessage) {
        val plain = ProtoBackend.encode(m)
        try {
            sending.withLock { transport.send(ProtoBackend.wrap { noise.encrypt(plain) }) }
        } finally {
            plain.wipe()
        }
    }

    suspend fun receive(): DesktopMessage {
        val frame = transport.receive()
        val plain = try { noise.decrypt(frame) } catch (_: ProtoException) { throw UnsealError.ProtocolViolation("decrypt") }
        val m = try { ProtoBackend.decode(plain) } finally { plain.wipe() }
        if (m is DesktopMessage.Error) throw desktopError(m.code)
        return m
    }

    fun close() = transport.close()

    companion object {
        /** IKpsk2 initiator handshake (2 frames). 3 s timeout. */
        suspend fun handshake(transport: FrameTransport, mode: NoiseMode, psk: ByteArray, localPriv: ByteArray, remotePub: ByteArray): SecureChannel {
            val session = mode == NoiseMode.SESSION
            // Until the handshake ends the peer is nobody: in a session any failure only means "not a confirmed Mac".
            val failed = if (session) UnsealError.MacUnconfirmed else UnsealError.HandshakeFailed
            try {
                val hs = ProtoBackend.newInitiator(mode, psk, localPriv, remotePub)
                transport.send(ProtoBackend.wrap { hs.writeHandshake() })
                val reply = try {
                    within(3000, "handshake") { transport.receive() }
                } catch (e: UnsealError) {
                    throw if (session || e == UnsealError.ConnectionClosed) failed else e
                }
                // The IKpsk2 reply is exactly 48 bytes; anything shorter is an unencrypted refusal (a hint only, nothing is deleted).
                if (reply.size < 48) {
                    throw if (session) failed else ProtoBackend.decodePreHandshakeError(reply)?.let(::pairingRefusal) ?: failed
                }
                try { hs.readHandshake(reply) } catch (_: ProtoException) { throw failed }
                if (!hs.isHandshakeFinished()) throw failed
                return SecureChannel(transport, hs, ProtoBackend.wrap { hs.handshakeHash() })
            } catch (e: Throwable) {
                transport.close()
                throw e
            }
        }

        private fun desktopError(code: String): UnsealError = when (code) {
            "unknown_phone", "unpaired", "not_paired" -> UnsealError.MacForgotPhone
            else -> UnsealError.DesktopError(code)
        }

        /** Not encrypted: it only refines the text. */
        private fun pairingRefusal(code: String): UnsealError = when (code) {
            "unknown_phone" -> UnsealError.HandshakeFailed
            "pair_expired" -> UnsealError.QrExpired
            "pair_used" -> UnsealError.PairRejected("used")
            else -> UnsealError.DesktopError(code)
        }
    }
}
