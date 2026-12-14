package app.unseal.kit

import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECFieldFp
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec

class UnlockKey(val name: String, /** SEC1 uncompressed, 65 B */ val publicKey: ByteArray, val level: KeyLevel)

/** P_unlock: P-256 key agreement keys. The private part never leaves the provider. */
interface UnlockKeyProvider {
    suspend fun createKey(): UnlockKey

    /**
     * Z_p = ECDH(P_unlock, ePub): the raw X coordinate, 32 B. Asks for the fingerprint every time, and the fingerprint
     * unlocks this one operation. Cancelling the coroutine takes the question off the screen. The caller must wipe the result.
     */
    suspend fun sharedSecret(name: String, peerPublicKey: ByteArray, reason: String): ByteArray
    fun deleteKey(name: String)

    /** Deletes the keys that no record uses: left over if the app was killed in the middle of pairing. */
    fun deleteKeysExcept(used: Set<String>)
}

internal object P256 {
    private val params: ECParameterSpec by lazy {
        AlgorithmParameters.getInstance("EC").apply { init(ECGenParameterSpec("secp256r1")) }.getParameterSpec(ECParameterSpec::class.java)
    }

    fun encode(key: ECPublicKey): ByteArray = byteArrayOf(4) + fixed(key.w.affineX) + fixed(key.w.affineY)

    /** Refuses points that are not on the curve. */
    fun decode(sec1: ByteArray): ECPublicKey {
        if (sec1.size != 65 || sec1[0] != 4.toByte()) throw UnsealError.ProtocolViolation("bad e_pub")
        val x = BigInteger(1, sec1.copyOfRange(1, 33))
        val y = BigInteger(1, sec1.copyOfRange(33, 65))
        val p = (params.curve.field as ECFieldFp).p
        val right = (x.pow(3) + params.curve.a * x + params.curve.b).mod(p)
        if (x >= p || y >= p || y.pow(2).mod(p) != right) throw UnsealError.ProtocolViolation("bad e_pub")
        return KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(ECPoint(x, y), params)) as ECPublicKey
    }

    private fun fixed(n: BigInteger): ByteArray {
        val b = n.toByteArray()
        return if (b.size >= 32) b.copyOfRange(b.size - 32, b.size) else ByteArray(32 - b.size) + b
    }
}
