package app.unseal.kit

import java.net.InetAddress
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.PrivateKey
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlin.test.assertEquals
import kotlin.test.fail
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ClosedReceiveChannelException
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.receiveAsFlow
import uniffi.unseal_proto.Message
import uniffi.unseal_proto.NoiseMode
import uniffi.unseal_proto.NoiseSession

/** Two ends of a connection in memory. */
class MemoryTransport private constructor(private val input: Channel<ByteArray>, private val output: Channel<ByteArray>) : FrameTransport {
    var closed = false
        private set

    override suspend fun send(frame: ByteArray) {
        if (output.trySend(frame).isFailure) throw UnsealError.ConnectionClosed
    }

    override suspend fun receive(): ByteArray =
        try { input.receive() } catch (_: ClosedReceiveChannelException) { throw UnsealError.ConnectionClosed }

    override fun close() {
        closed = true
        input.close()
        output.close()
    }

    companion object {
        fun pair(): Pair<MemoryTransport, MemoryTransport> {
            val a = Channel<ByteArray>(Channel.UNLIMITED)
            val b = Channel<ByteArray>(Channel.UNLIMITED)
            return MemoryTransport(a, b) to MemoryTransport(b, a)
        }
    }
}

/** The Mac: the real Noise responder of the Rust core. */
class RustDesktop(val t: FrameTransport, mode: NoiseMode, priv: ByteArray, psk: ByteArray) {
    val noise = NoiseSession.newResponder(mode, priv, psk)

    suspend fun handshake() {
        noise.readHandshake(t.receive())
        t.send(noise.writeHandshake())
    }

    suspend fun recv(): Message = noise.openMessage(t.receive())
    suspend fun send(m: Message) = t.send(noise.sealMessage(m))

    suspend fun greet() {
        handshake()
        assertEquals("android", (recv() as Message.Hello).platform)
        send(Message.HelloAck(1u, "d", "Mac"))
    }
}

fun newKey(): KeyPair = KeyPairGenerator.getInstance("EC").run { initialize(ECGenParameterSpec("secp256r1")); generateKeyPair() }

fun ecdh(priv: PrivateKey, pub: ByteArray): ByteArray = KeyAgreement.getInstance("ECDH").run {
    init(priv)
    doPhase(P256.decode(pub), true)
    generateSecret()
}

/** Keys in memory. [ask] stands for the panel with the fingerprint. */
class SoftwareKeys(var ask: suspend () -> Unit = {}) : UnlockKeyProvider {
    val keys = mutableMapOf<String, KeyPair>()
    private var count = 0

    override suspend fun createKey(): UnlockKey {
        val name = "key${count++}"
        val k = newKey().also { keys[name] = it }
        return UnlockKey(name, P256.encode(k.public as ECPublicKey), KeyLevel.SOFTWARE)
    }

    override suspend fun sharedSecret(name: String, peerPublicKey: ByteArray, reason: String): ByteArray {
        val key = keys[name] ?: throw UnsealError.UnlockKeyInvalidated
        ask()
        return ecdh(key.private, peerPublicKey)
    }

    override fun deleteKey(name: String) { keys -= name }
    override fun deleteKeysExcept(used: Set<String>) { keys.keys.retainAll(used) }
}

object TestVault : Vault {
    private val key = SecretKeySpec(ByteArray(32) { 7 }, "AES")

    override fun seal(name: String, plain: ByteArray): ByteArray = Cipher.getInstance("AES/GCM/NoPadding").run {
        init(Cipher.ENCRYPT_MODE, key)
        updateAAD(name.encodeToByteArray())
        iv + doFinal(plain)
    }

    override fun open(name: String, sealed: ByteArray): ByteArray = Cipher.getInstance("AES/GCM/NoPadding").run {
        init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, sealed, 0, 12))
        updateAAD(name.encodeToByteArray())
        doFinal(sealed, 12, sealed.size - 12)
    }
}

/** A network where services appear when the test says so; [dial] gets the port. */
class FakeNetwork(val dial: suspend (Int) -> FrameTransport = { throw UnsealError.ConnectFailed("no") }) : LocalNetwork {
    val found = Channel<DiscoveredService>(Channel.UNLIMITED)

    override fun services(): Flow<DiscoveredService> = found.receiveAsFlow()
    override suspend fun connect(address: InetAddress, port: Int): FrameTransport = dial(port)
    override fun parseAddress(text: String): InetAddress? = InetAddress.getByName(text.substringBefore('%'))
}

fun bytes(n: Int, size: Int = 32) = ByteArray(size) { n.toByte() }

fun record(
    id: Int = 1, desktopStaticPub: ByteArray = bytes(2), priv: ByteArray = bytes(4), pskLT: ByteArray = bytes(8), kDisc: ByteArray = bytes(9),
    unlockKey: String = "none", unlockPub: ByteArray = byteArrayOf(4) + bytes(7, 64), keyLevel: KeyLevel = KeyLevel.TEE,
) = PairingRecord(
    bytes(id, 16), "Mac $id", desktopStaticPub, bytes(3, 16), priv, bytes(5), unlockKey, unlockPub, pskLT, kDisc, 1_700_000_000L + id, keyLevel,
)

fun request(n: Int, ttlMs: Long = 50_000, ePub: ByteArray = ByteArray(65)) =
    UnlockRequest(bytes(n, 16), "Mac", "Chrome", "a@b", ttlMs, bytes(4, 16), ePub)

suspend fun expect(expected: UnsealError, f: suspend () -> Unit) {
    try { f() } catch (e: UnsealError) { return assertEquals(expected, e) }
    fail("must fail with $expected")
}
