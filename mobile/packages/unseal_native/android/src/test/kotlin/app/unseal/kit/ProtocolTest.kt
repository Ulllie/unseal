package app.unseal.kit

import java.io.File
import java.math.BigInteger
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.file.Files
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPrivateKeySpec
import kotlin.concurrent.thread
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertTrue
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import uniffi.unseal_proto.Message
import uniffi.unseal_proto.NoiseMode
import uniffi.unseal_proto.PendingRequest
import uniffi.unseal_proto.QrPayload
import uniffi.unseal_proto.encodeMessage
import uniffi.unseal_proto.generateStaticKeypair
import uniffi.unseal_proto.phoneShare
import uniffi.unseal_proto.qrEncode

private fun h(s: String) = ByteArray(s.length / 2) { s.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

/** Against the real Rust core and the vectors of the desktop app. */
class ProtocolTest {
    private val vectors = JSONObject(File(System.getProperty("unseal.vectors")!!).readText())

    @Test fun qr() {
        val q = vectors.getJSONObject("qr")
        val inv = ProtoBackend.parseInvite(q.getString("encoded"))
        assertContentEquals(h(q.getString("desktop_id")), inv.desktopId)
        assertContentEquals(h(q.getString("d_static_pub")), inv.desktopStaticPub)
        assertContentEquals(h(q.getString("psk_qr")), inv.pskQR)
        assertEquals(listOf("192.168.1.10", "fe80::1%en0"), inv.addresses)
        assertEquals(51234, inv.port)
        assertEquals(1_800_000_120, inv.expiresAt)
        assertEquals(UnsealError.QrMalformed, assertFailsWith<UnsealError> { ProtoBackend.parseInvite("unseal://pair/v1#!!!") })
    }

    @Test fun codesAndTags() {
        val codes = vectors.getJSONArray("sas")
        for (v in List(codes.length(), codes::getJSONObject)) {
            assertEquals(v.getString("sas"), ProtoBackend.sas(h(v.getString("handshake_hash"))))
        }
        val d = vectors.getJSONObject("disc_tags")
        val k = h(d.getString("k_disc"))
        val t = d.getLong("unix_seconds")
        val tags = d.getJSONArray("accepted_windows")
        for (tag in List(tags.length(), tags::getString)) assertTrue(ProtoBackend.matchesSessionTag(k, tag, t))
        assertFalse(ProtoBackend.matchesSessionTag(k, "0000000000000000", t))
        assertTrue(ProtoBackend.matchesPairTag(h(d.getString("psk_qr")), d.getString("pair_tag")))
    }

    /** ECDH of the platform and the share of the Rust core give what the desktop expects. */
    @Test fun share() {
        val v = vectors.getJSONObject("phone_share")
        fun b(name: String) = h(v.getString(name))
        val params = AlgorithmParameters.getInstance("EC").apply { init(ECGenParameterSpec("secp256r1")) }.getParameterSpec(ECParameterSpec::class.java)
        val priv = KeyFactory.getInstance("EC").generatePrivate(ECPrivateKeySpec(BigInteger(1, b("p_unlock_private_scalar")), params))
        val zp = ecdh(priv, b("e_pub"))
        assertContentEquals(b("z_p"), zp)
        val rec = PairingRecord(b("desktop_id"), "", ByteArray(0), b("phone_id"), ByteArray(0), ByteArray(0), "", b("p_unlock_pub"), ByteArray(0), ByteArray(0), 0, KeyLevel.TEE)
        val req = UnlockRequest(bytes(1, 16), "", "", "", 1, b("slot_id"), b("e_pub"))
        assertContentEquals(b("share"), ProtoBackend.phoneShare(zp, req, rec))
    }

    @Test fun pointsOffTheCurveAreRefused() {
        val good = h(vectors.getJSONObject("phone_share").getString("e_pub"))
        assertContentEquals(good, P256.encode(P256.decode(good)))
        for (bad in listOf(good.copyOf().also { it[64] = (it[64] + 1).toByte() }, ByteArray(65), good.copyOf(64), byteArrayOf(4) + bytes(-1, 64))) {
            assertIs<UnsealError.ProtocolViolation>(assertFailsWith<UnsealError> { P256.decode(bad) })
        }
    }

    @Test fun pairingAndUnlock() = runBlocking {
        val mac = generateStaticKeypair()
        val id = bytes(0x21, 16)
        val pskQR = bytes(0x22)
        val uri = qrEncode(QrPayload(id, mac.publicKey, pskQR, listOf("127.0.0.1"), 1u, (System.currentTimeMillis() / 1000 + 120).toULong(), "E2E Mac"))
        val store = PairingStore(Files.createTempDirectory("unseal").toFile(), TestVault)
        val keys = SoftwareKeys()

        val (phoneSide, macSide) = MemoryTransport.pair()
        val pairing = PairingSession(keys, store, "Pixel") { phoneSide }
        val desktop = RustDesktop(macSide, NoiseMode.PAIR, mac.privateKey, pskQR)
        val pskLT = bytes(0x23)
        val asked = async {
            desktop.greet()
            val req = desktop.recv() as Message.PairReq
            assertIs<Message.PairConfirm>(desktop.recv())
            desktop.send(Message.PairAccept(id, "E2E‮ Mac", pskLT, bytes(0x24)))
            req
        }
        val code = pairing.start(uri)
        assertEquals(desktop.noise.sas(), code)
        assertTrue(store.load().records.isEmpty(), "nothing is saved before both sides agree")
        val rec = pairing.confirm()
        assertEquals("Pixel", asked.await().name)
        assertContentEquals(rec.unlockPub, asked.await().pUnlock)
        assertEquals("E2E Mac", rec.desktopName)
        assertEquals(rec.id, store.load().records.single().id)
        assertEquals(setOf(rec.unlockKey), keys.keys.keys)

        val (phone2, mac2) = MemoryTransport.pair()
        val d2 = RustDesktop(mac2, NoiseMode.SESSION, mac.privateKey, pskLT)
        val e = newKey()
        val ePub = P256.encode(e.public as java.security.interfaces.ECPublicKey)
        val slot = bytes(0x25, 16)
        val rid = bytes(0x26, 16)
        val approved = async {
            d2.greet()
            assertContentEquals(rec.pStaticPub, d2.noise.remoteStaticPublic())
            assertIs<Message.GetPending>(d2.recv())
            d2.send(Message.Pending(listOf(PendingRequest(rid, "unlock", "E2E Mac", "Chrome", "me@x", 50_000u, slot, ePub))))
            (d2.recv() as Message.Approve).also { d2.send(Message.Result(rid, "ok")) }
        }
        coroutineScope {
            val session = DesktopSession(store.load().records.single(), this)
            session.open(phone2)
            val req = (session.events.receive() as SessionEvent.Pending).requests.single()
            session.approve(req, keys) { }
            val zp = ecdh(e.private, rec.unlockPub)
            assertContentEquals(phoneShare(zp, slot, id, rec.phoneId, rec.unlockPub, ePub), approved.await().share)
            assertEquals("ok", (session.events.receive() as SessionEvent.Result).status)
            session.close()
        }
    }

    /** Anyone can answer without encryption or under a false key: no advice to pair again follows from that. */
    @Test fun onlyTheMacItselfCanSayItForgotThePhone() = runBlocking {
        val real = generateStaticKeypair()
        val fake = generateStaticKeypair()
        val psk = bytes(8)
        val rec = record(desktopStaticPub = real.publicKey, pskLT = psk)
        suspend fun answer(expected: UnsealError, mac: suspend (FrameTransport) -> Unit) = coroutineScope {
            val (p, d) = MemoryTransport.pair()
            launch { mac(d) }
            expect(expected) { DesktopSession(rec, this).open(p) }
            assertTrue(p.closed)
        }
        answer(UnsealError.MacUnconfirmed) { it.receive(); it.send(encodeMessage(Message.Error("unknown_phone"))) }
        answer(UnsealError.MacUnconfirmed) { it.receive(); it.close() }
        answer(UnsealError.MacUnconfirmed) {
            val d = RustDesktop(it, NoiseMode.SESSION, fake.privateKey, psk)
            try { d.handshake() } catch (_: uniffi.unseal_proto.ProtoException) { it.send(ByteArray(48)) }
        }
        answer(UnsealError.MacForgotPhone) {
            val d = RustDesktop(it, NoiseMode.SESSION, real.privateKey, psk)
            d.handshake()
            d.recv()
            d.send(Message.Error("unknown_phone"))
        }
        assertFalse(UnsealError.MacUnconfirmed.suggestsRepairing)
    }

    @Test fun refusalsWhilePairing() = runBlocking {
        for ((code, expected) in listOf("pair_expired" to UnsealError.QrExpired, "pair_used" to UnsealError.PairRejected("used"), "busy" to UnsealError.DesktopError("busy"))) {
            val (p, d) = MemoryTransport.pair()
            launch { d.receive(); d.send(encodeMessage(Message.Error(code))) }
            val keys = generateStaticKeypair()
            expect(expected) { SecureChannel.handshake(p, NoiseMode.PAIR, bytes(0), keys.privateKey, generateStaticKeypair().publicKey) }
        }
    }

    @Test fun framesOverTcp() = runBlocking {
        val server = ServerSocket(0, 1, InetAddress.getLoopbackAddress())
        var got = ByteArray(0)
        thread {
            server.accept().use { s ->
                got = s.getInputStream().readNBytes(7)
                s.getOutputStream().write(byteArrayOf(0, 2, 9, 8))
            }
        }
        val t = TcpFrameTransport.connect(InetAddress.getLoopbackAddress(), server.localPort)
        t.send("hello".encodeToByteArray())
        assertContentEquals(byteArrayOf(9, 8), t.receive())
        assertContentEquals(byteArrayOf(0, 5) + "hello".encodeToByteArray(), got)
        expect(UnsealError.ConnectionClosed) { t.receive() }
        t.close()
        server.close()
        assertIs<UnsealError.ConnectFailed>(assertFailsWith<UnsealError> { TcpFrameTransport.connect(InetAddress.getLoopbackAddress(), 1) })
        assertFailsWith<UnsealError> { encodeFrame(ByteArray(65_536)) }
        Unit
    }
}
