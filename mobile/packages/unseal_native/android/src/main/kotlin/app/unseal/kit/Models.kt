package app.unseal.kit

/** Overwrites the contents, as far as the JVM allows. */
fun ByteArray.wipe() = fill(0)

val ByteArray.hex: String get() = joinToString("") { "%02x".format(it) }

/** Monotonic time. Requests do not outlive the screen, so it may stand still while the phone sleeps. */
internal fun nowMs(): Long = System.nanoTime() / 1_000_000

/**
 * A name sent by the other side, made safe to show in a security question: one short line
 * without control and invisible characters that could reorder or hide the text.
 */
internal fun cleanText(raw: String, max: Int, fallback: String): String {
    val hidden = setOf(
        Character.CONTROL, Character.FORMAT, Character.LINE_SEPARATOR, Character.PARAGRAPH_SEPARATOR,
        Character.PRIVATE_USE, Character.SURROGATE, Character.UNASSIGNED,
    )
    val out = StringBuilder()
    raw.codePoints().filter { Character.getType(it).toByte() !in hidden }.limit(max.toLong()).forEach(out::appendCodePoint)
    return out.trim().toString().ifEmpty { fallback }
}

/** The decoded QR code. */
class PairingInvite(
    val desktopId: ByteArray, // 16
    val desktopStaticPub: ByteArray, // 32
    val pskQR: ByteArray, // 32
    val addresses: List<String>,
    val port: Int,
    val expiresAt: Long, // unix seconds
    val desktopName: String,
)

/** Where the private part of P_unlock lives. */
enum class KeyLevel(val title: String) {
    STRONGBOX("StrongBox"),
    TEE("Защищённая среда (TEE)"),

    /** Only in debug builds (the emulator). */
    SOFTWARE("ПРОГРАММНЫЙ (debug)"),
}

/** A paired Mac. Stored encrypted. Holds secrets (`pStaticPriv`, `pskLT`, `kDisc`): never log it. */
class PairingRecord(
    val desktopId: ByteArray,
    val desktopName: String,
    val desktopStaticPub: ByteArray,
    val phoneId: ByteArray,
    val pStaticPriv: ByteArray, // X25519, software
    val pStaticPub: ByteArray,
    /** Name of P_unlock in the Android Keystore. The key itself never leaves it. */
    val unlockKey: String,
    val unlockPub: ByteArray, // 65 B SEC1
    val pskLT: ByteArray,
    val kDisc: ByteArray,
    val pairedAt: Long, // unix seconds
    val keyLevel: KeyLevel,
) {
    val id: String = desktopId.hex
}

/** Contents of pair_accept. */
class PairAccept(val desktopId: ByteArray, val name: String, val pskLT: ByteArray, val kDisc: ByteArray)

/** A request from `pending`. Lives in memory only, never written to disk. */
class UnlockRequest(
    val rid: ByteArray,
    val desktop: String,
    val browser: String,
    val account: String,
    val ttlMs: Long,
    val slotId: ByteArray,
    val ePub: ByteArray,
    /** Monotonic time of arrival (does not depend on the clock of the Mac). */
    val receivedAt: Long = nowMs(),
) {
    val id: String = rid.hex

    fun remainingMs(now: Long = nowMs()): Long = (ttlMs - (now - receivedAt)).coerceAtLeast(0)

    internal fun cleaned() = UnlockRequest(
        rid,
        desktop = cleanText(desktop, 60, "Mac"),
        browser = cleanText(browser, 60, "браузере"),
        account = cleanText(account, 80, "аккаунт без имени"),
        ttlMs = ttlMs.coerceIn(0, 120_000),
        slotId, ePub, receivedAt,
    )
}

object ResultStatus {
    const val OK = "ok"
    const val EXPIRED = "expired"
    const val UNKNOWN = "unknown"
    const val DECRYPT_FAILED = "decrypt_failed"
    const val CANCELLED = "cancelled"
}

/** Messages from the phone to the desktop. */
sealed interface PhoneMessage {
    class Hello(val app: String) : PhoneMessage
    class PairReq(val phoneId: ByteArray, val name: String, val pUnlock: ByteArray) : PhoneMessage
    data object PairConfirm : PhoneMessage
    data object PairCancel : PhoneMessage
    data object GetPending : PhoneMessage
    class Approve(val rid: ByteArray, val share: ByteArray) : PhoneMessage
    class Deny(val rid: ByteArray) : PhoneMessage
    data object Unpair : PhoneMessage
}

/** Messages from the desktop to the phone. */
sealed interface DesktopMessage {
    class HelloAck(val app: String, val name: String) : DesktopMessage
    class PairAccepted(val accept: PairAccept) : DesktopMessage
    class PairReject(val reason: String) : DesktopMessage
    class Pending(val requests: List<UnlockRequest>) : DesktopMessage
    class Result(val rid: ByteArray, val status: String) : DesktopMessage
    class Error(val code: String) : DesktopMessage
}
