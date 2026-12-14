package app.unseal.kit

import uniffi.unseal_proto.Message
import uniffi.unseal_proto.NoiseMode
import uniffi.unseal_proto.NoiseSession
import uniffi.unseal_proto.ProtoException
import uniffi.unseal_proto.decodeMessage
import uniffi.unseal_proto.decodePrehandshakeError
import uniffi.unseal_proto.encodeMessage
import uniffi.unseal_proto.generateStaticKeypair as newStaticKeypair
import uniffi.unseal_proto.pairDiscTag
import uniffi.unseal_proto.phoneShare as derivePhoneShare
import uniffi.unseal_proto.qrDecode
import uniffi.unseal_proto.sasFromHandshakeHash
import uniffi.unseal_proto.sessionDiscTagMatches

class StaticKeys(val priv: ByteArray, val pub: ByteArray)

/**
 * The protocol core `unseal-proto` (Rust, UniFFI). Noise, CBOR, KDF, SAS, QR decoding and the mDNS tags live only there:
 * no cryptography and no CBOR here.
 */
object ProtoBackend {
    fun parseInvite(uri: String): PairingInvite {
        val q = try { qrDecode(uri) } catch (_: ProtoException) { throw UnsealError.QrMalformed }
        return PairingInvite(q.desktopId, q.dStaticPub, q.pskQr, q.addrs, q.port.toInt(), q.exp.toLong(), q.name)
    }

    fun generateStaticKeypair(): StaticKeys = newStaticKeypair().let { StaticKeys(it.privateKey, it.publicKey) }

    fun newInitiator(mode: NoiseMode, psk: ByteArray, localPriv: ByteArray, remotePub: ByteArray): NoiseSession =
        wrap { NoiseSession.newInitiator(mode, localPriv, remotePub, psk) }

    fun encode(m: PhoneMessage): ByteArray = wrap {
        encodeMessage(
            when (m) {
                is PhoneMessage.Hello -> Message.Hello(1u, m.app, "android")
                is PhoneMessage.PairReq -> Message.PairReq(m.phoneId, m.name, m.pUnlock)
                PhoneMessage.PairConfirm -> Message.PairConfirm
                PhoneMessage.PairCancel -> Message.PairCancel
                PhoneMessage.GetPending -> Message.GetPending
                is PhoneMessage.Approve -> Message.Approve(m.rid, m.share)
                is PhoneMessage.Deny -> Message.Deny(m.rid)
                PhoneMessage.Unpair -> Message.Unpair
            },
        )
    }

    fun decode(bytes: ByteArray): DesktopMessage {
        val m = try { decodeMessage(bytes) } catch (e: ProtoException) { throw UnsealError.ProtocolViolation(e.message ?: "cbor") }
        return when (m) {
            is Message.HelloAck -> DesktopMessage.HelloAck(m.app, m.name)
            is Message.PairAccept -> DesktopMessage.PairAccepted(PairAccept(m.desktopId, m.name, m.pskLt, m.kDisc))
            is Message.PairReject -> DesktopMessage.PairReject(m.reason)
            is Message.Pending -> DesktopMessage.Pending(
                m.reqs.map { UnlockRequest(it.rid, it.desktop, it.browser, it.account, it.ttlMs.toLong(), it.slotId, it.ePub) },
            )
            is Message.Result -> DesktopMessage.Result(m.rid, m.status)
            is Message.Error -> DesktopMessage.Error(m.code)
            else -> throw UnsealError.ProtocolViolation("unexpected message from desktop")
        }
    }

    /** "123 456" */
    fun sas(handshakeHash: ByteArray): String = sasFromHandshakeHash(handshakeHash)

    /** HKDF of the share. The caller wipes `zp`. */
    fun phoneShare(zp: ByteArray, req: UnlockRequest, rec: PairingRecord): ByteArray =
        wrap { derivePhoneShare(zp, req.slotId, rec.desktopId, rec.phoneId, rec.unlockPub, req.ePub) }

    /** Whether the TXT tag `t=` (16 hex) matches k_disc for the windows -1/0/+1. */
    fun matchesSessionTag(kDisc: ByteArray, tag: String, unixSeconds: Long): Boolean = sessionDiscTagMatches(kDisc, unixSeconds.toULong(), tag)

    fun matchesPairTag(pskQR: ByteArray, tag: String): Boolean = pairDiscTag(pskQR) == tag

    /** An unencrypted refusal before the handshake. Not authenticated: only a hint for the UI. */
    fun decodePreHandshakeError(frame: ByteArray): String? = decodePrehandshakeError(frame)

    internal inline fun <T> wrap(f: () -> T): T = try { f() } catch (e: ProtoException) { throw UnsealError.Backend(e.message ?: "?") }
}
