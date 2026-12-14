package app.unseal.kit

import java.net.InetAddress
import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertIs
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertSame
import kotlin.test.assertTrue
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import uniffi.unseal_proto.Message
import uniffi.unseal_proto.NoiseMode
import uniffi.unseal_proto.PendingRequest
import uniffi.unseal_proto.generateStaticKeypair
import uniffi.unseal_proto.sessionDiscTag

/** The states of the main screen. */
class AppControllerTest {
    private val mac = record(1).id
    private val other = record(2).id
    private val keys = SoftwareKeys()
    private val desktopKeys = generateStaticKeypair()

    private fun test(body: suspend CoroutineScope.() -> Unit) = runBlocking {
        withTimeout(10_000) {
            body()
            coroutineContext.cancelChildren() // what the controller has started goes on by itself
        }
    }

    private fun CoroutineScope.controller(net: LocalNetwork = FakeNetwork(), vararg records: PairingRecord = arrayOf(record(1), record(2))): AppController {
        val store = PairingStore(Files.createTempDirectory("unseal").toFile(), TestVault)
        records.forEach(store::save)
        return AppController(store, net, this, { "Pixel" }) { keys }
    }

    private suspend fun until(what: () -> Boolean) { while (!what()) delay(5) }

    @Test fun aNewRequestCannotBeConfirmedAtOnce() = test {
        val c = controller()
        c.handle(MonitorEvent.Requests(mac, listOf(request(1))))
        assertIs<AppController.Flow.Requested>(c.flow)
        assertEquals(1, c.requestCount)
        c.approve(request(1).id)
        assertIs<AppController.Flow.Requested>(c.flow, "a touch from the previous screen is ignored")
        delay(800)
        assertTrue(c.armed)
        c.approve(request(7).id)
        assertIs<AppController.Flow.Requested>(c.flow, "only the request on screen can be confirmed")
        c.approve(request(1).id)
        assertIs<AppController.Flow.Authenticating>(c.flow)
    }

    @Test fun theRequestOnScreenStays() = test {
        val c = controller()
        c.handle(MonitorEvent.Requests(other, listOf(request(2))))
        c.handle(MonitorEvent.Requests(mac, listOf(request(1))))
        assertEquals(request(2).id, c.flow.item?.id)
        c.deny(request(1).id)
        assertEquals(request(2).id, c.flow.item?.id)
        c.deny(request(2).id)
        assertEquals(request(1).id, c.flow.item?.id)
    }

    @Test fun anExpiredRequestGoesAway() = test {
        val c = controller()
        c.handle(MonitorEvent.Requests(mac, listOf(request(1, ttlMs = 200))))
        assertNotNull(c.flow.item)
        delay(800)
        assertSame(AppController.Flow.Idle, c.flow)
    }

    @Test fun onlyTheMacItselfCallsForPairingAgain() = test {
        val c = controller()
        c.handle(MonitorEvent.SessionClosed(mac, UnsealError.MacUnconfirmed))
        assertSame(AppController.Flow.Idle, c.flow)
        assertNull(c.repairSuggested)
        c.handle(MonitorEvent.SessionClosed(mac, UnsealError.MacForgotPhone))
        assertIs<AppController.Flow.Failure>(c.flow)
        assertEquals(mac, c.repairSuggested)
    }

    @Test fun changesAreReportedOncePerBatch() = test {
        val c = controller()
        delay(50)
        var calls = 0
        c.onChange = { calls += 1 }
        c.handle(MonitorEvent.Requests(mac, listOf(request(1))))
        delay(100)
        assertEquals(1, calls)
    }

    @Test fun keysWithoutARecordAreDeletedAtStart() = test {
        val used = keys.createKey()
        keys.createKey()
        controller(records = arrayOf(record(1, unlockKey = used.name)))
        assertEquals(setOf(used.name), keys.keys.keys)
    }

    // ---- with a Mac on the other end ----

    private class Connected(val c: AppController, val desktop: RustDesktop)

    private fun tag(r: PairingRecord) = mapOf("t" to sessionDiscTag(r.kDisc, (System.currentTimeMillis() / 1000).toULong()))
    private val loopback = listOf(InetAddress.getLoopbackAddress())

    /** A controller with an open session and the request 1 on screen, ready to be confirmed. */
    private suspend fun CoroutineScope.connected(ttlMs: UInt = 50_000u): Connected {
        val key = keys.createKey()
        val rec = record(1, desktopStaticPub = desktopKeys.publicKey, unlockKey = key.name, unlockPub = key.publicKey)
        val (p, d) = MemoryTransport.pair()
        val net = FakeNetwork { p }
        val c = controller(net, rec)
        c.startMonitoring()
        net.found.send(DiscoveredService("mac", loopback, 1, tag(rec)))
        val desktop = RustDesktop(d, NoiseMode.SESSION, desktopKeys.privateKey, rec.pskLT)
        desktop.greet()
        desktop.recv()
        val ePub = P256.encode(newKey().public as java.security.interfaces.ECPublicKey)
        desktop.send(Message.Pending(listOf(PendingRequest(bytes(1, 16), "unlock", "Mac", "Chrome", "a@b", ttlMs, bytes(4, 16), ePub))))
        until { c.armed }
        return Connected(c, desktop)
    }

    @Test fun successOnlyAfterTheMacSaysSo() = test {
        val x = connected()
        x.c.approve(request(1).id)
        assertIs<Message.Approve>(x.desktop.recv())
        delay(50)
        assertIs<AppController.Flow.Sending>(x.c.flow)
        assertEquals(0, x.c.successCount)
        x.desktop.send(Message.Result(bytes(1, 16), "ok"))
        until { x.c.flow is AppController.Flow.Success }
        assertEquals(1, x.c.successCount)
    }

    /** The question about the fingerprint leaves the screen together with the request, and nothing is sent. */
    @Test fun theFingerprintIsNotAskedForARequestThatIsGone() = test {
        suspend fun gone(ttlMs: UInt = 50_000u, title: String?, leave: suspend (Connected) -> Unit) {
            val cancelled = CompletableDeferred<Unit>()
            val asked = CompletableDeferred<Unit>()
            keys.ask = { asked.complete(Unit); try { awaitCancellation() } finally { cancelled.complete(Unit) } }
            val x = connected(ttlMs)
            x.c.approve(request(1).id)
            asked.await()
            leave(x)
            cancelled.await()
            assertEquals(title, (x.c.flow as? AppController.Flow.Failure)?.title)
            assertNull(withTimeoutOrNothing { x.desktop.recv() })
        }
        gone(title = "Запрос отменён") { it.desktop.send(Message.Pending(emptyList())) }
        gone(ttlMs = 900u, title = "Запрос истёк") { }
        gone(title = null) { it.c.stopMonitoring() }
        gone(title = "Связь с Mac прервалась") { it.desktop.t.close() }
    }

    /** Null if nothing but silence or the end of the connection. */
    private suspend fun withTimeoutOrNothing(f: suspend () -> Message): Message? =
        withTimeoutOrNull(100) { try { f() } catch (_: UnsealError) { null } }

    @Test fun cancellingTheFingerprintReturnsToTheRequest() = test {
        keys.ask = { throw UnsealError.BiometryCancelled }
        val x = connected()
        x.c.approve(request(1).id)
        delay(50)
        assertIs<AppController.Flow.Requested>(x.c.flow)
        assertTrue(x.c.armed)
    }

    @Test fun oneFailureOfTheKeyIsNoReasonToPairAgain() = test {
        keys.ask = { throw UnsealError.UnlockKeyInvalidated }
        val x = connected()
        x.c.approve(request(1).id)
        until { x.c.flow is AppController.Flow.Failure }
        assertNull(x.c.repairSuggested)
        assertTrue(x.c.canRetry)
        x.c.retry()
        until { x.c.repairSuggested != null }
        assertTrue(!x.c.canRetry)
    }

    /** False advertisements with the tag of the Mac do not hide the real one, and a false session does not replace it. */
    @Test fun falseAnnouncementsDoNotHideTheMac() = test {
        val rec = record(1, desktopStaticPub = desktopKeys.publicKey)
        val (p, d) = MemoryTransport.pair()
        val net = FakeNetwork { port -> if (port == 1) p else MemoryTransport.pair().first }
        val m = RequestsMonitor(listOf(rec), net, this) { }
        launch { RustDesktop(d, NoiseMode.SESSION, desktopKeys.privateKey, rec.pskLT).greet() }
        repeat(5) { i -> launch { m.consider(DiscoveredService("fake$i", loopback, 2, tag(rec))) } }
        delay(50)
        withTimeout(2000) { m.consider(DiscoveredService("mac", loopback, 1, tag(rec))) }
        val s = assertNotNull(m.session(rec.id))
        m.consider(DiscoveredService("fake9", loopback, 2, tag(rec)))
        assertSame(s, m.session(rec.id))
        m.stop()
    }
}
