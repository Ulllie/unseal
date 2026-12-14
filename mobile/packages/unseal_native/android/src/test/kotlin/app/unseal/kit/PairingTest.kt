package app.unseal.kit

import java.io.File
import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import uniffi.unseal_proto.Message
import uniffi.unseal_proto.NoiseMode
import uniffi.unseal_proto.QrPayload
import uniffi.unseal_proto.generateStaticKeypair
import uniffi.unseal_proto.qrEncode

class PairingTest {
    private val mac = generateStaticKeypair()
    private val dir: File = Files.createTempDirectory("unseal").toFile()
    private val store = PairingStore(dir, TestVault)
    private val keys = SoftwareKeys()

    private fun uri(expiresIn: Long = 120) =
        qrEncode(QrPayload(bytes(1, 16), mac.publicKey, bytes(3), listOf("127.0.0.1"), 1u, (System.currentTimeMillis() / 1000 + expiresIn).toULong(), "Mac"))

    private fun session(t: FrameTransport) = PairingSession(keys, store, "Pixel") { t }

    @Test fun badCodes() = runBlocking {
        val (p, _) = MemoryTransport.pair()
        expect(UnsealError.QrExpired) { session(p).start(uri(-1)) }
        expect(UnsealError.QrMalformed) { session(p).start("https://x") }
    }

    @Test fun aFailedPairingLeavesNothingBehind() = runBlocking {
        val (p, d) = MemoryTransport.pair()
        val desktop = RustDesktop(d, NoiseMode.PAIR, mac.privateKey, bytes(3))
        launch {
            desktop.greet()
            desktop.recv()
            desktop.recv()
            desktop.send(Message.PairReject("user_rejected"))
        }
        val s = session(p)
        s.start(uri())
        assertEquals(1, keys.keys.size)
        expect(UnsealError.PairRejected("user_rejected")) { s.confirm() }
        assertTrue(store.load().records.isEmpty())
        assertTrue(keys.keys.isEmpty())
        assertTrue(p.closed)
    }

    @Test fun pairingAgainIsNoticedAndReplacesOnlyAtTheEnd() = runBlocking {
        for (sameKey in listOf(true, false)) {
            keys.keys.clear()
            val old = keys.createKey()
            store.save(record(desktopStaticPub = if (sameKey) mac.publicKey else bytes(99), unlockKey = old.name))
            suspend fun start(): Pair<PairingSession, RustDesktop> {
                val (p, d) = MemoryTransport.pair()
                val desktop = RustDesktop(d, NoiseMode.PAIR, mac.privateKey, bytes(3))
                val greeting = launch { desktop.greet(); desktop.recv() }
                val s = session(p)
                s.start(uri())
                greeting.join()
                return s to desktop
            }

            val (cancelled, _) = start()
            assertEquals(if (sameKey) PairingSession.Known.SameKey("Mac 1") else PairingSession.Known.OtherKey("Mac 1"), cancelled.known)
            cancelled.cancel()
            assertEquals(old.name, store.load().records.single().unlockKey)
            assertEquals(setOf(old.name), keys.keys.keys)

            val (s, desktop) = start()
            val done = async { s.confirm() }
            desktop.recv()
            desktop.send(Message.PairAccept(bytes(1, 16), "Mac", bytes(5), bytes(6)))
            val rec = done.await()
            assertEquals(rec.unlockKey, store.load().records.single().unlockKey)
            assertEquals(setOf(rec.unlockKey), keys.keys.keys, "the key of the old record is gone")
        }
    }

    @Test fun storage() {
        assertTrue(PairingStore(File(dir, "absent"), TestVault).load().complete)
        val r = record()
        store.save(r)
        store.save(record(id = 2))
        val back = store.load()
        assertTrue(back.complete)
        assertEquals(listOf("Mac 1", "Mac 2"), back.records.map { it.desktopName })
        assertContentEquals(r.pskLT, back.records[0].pskLT)
        assertContentEquals(r.pStaticPriv, back.records[0].pStaticPriv)
        assertEquals(KeyLevel.TEE, back.records[0].keyLevel)
        assertFalse(File(dir, "${r.id}.mac").readBytes().decodeToString().contains("Mac 1"))

        // A record moved under another name, or damaged, is not accepted, and its key is not taken for unused.
        File(dir, "${r.id}.mac").copyTo(File(dir, "${record(id = 2).id}.mac"), overwrite = true)
        val damaged = store.load()
        assertFalse(damaged.complete)
        assertEquals(listOf("Mac 1"), damaged.records.map { it.desktopName })
        store.delete(r.id)
        assertTrue(store.load().records.isEmpty())
    }

    @Test fun textsFromTheMacAreOneCleanLine() {
        assertEquals("Chromeevil", cleanText("Chrome\n‮evil​", 60, "x"))
        assertEquals("x", cleanText("‏\n ", 60, "x"))
        assertEquals(60, cleanText("a".repeat(500), 60, "x").length)
        assertEquals("Мой Mac 💻", cleanText("Мой Mac 💻", 60, "x"))
    }
}
