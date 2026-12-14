package app.unseal.unseal_native

import app.unseal.kit.ProtoBackend
import java.util.Random
import java.util.zip.GZIPInputStream
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

/** `mac-qr.gray.gz` is the code as the Mac draws it, one byte per pixel: round dots, soft corners and a hole for the logo. */
class QrReaderTest {
    private val code = GZIPInputStream(javaClass.getResourceAsStream("/mac-qr.gray.gz")!!).readBytes()
    private val size = sqrt(code.size.toDouble()).toInt()

    /** A noisy frame of the camera with the code [side] pixels wide, turned by [degrees]. */
    private fun frame(side: Int, degrees: Double, around: Int): ByteArray {
        val a = Math.toRadians(degrees)
        val random = Random(1)
        fun at(x: Double, y: Double): Int {
            val u = (x * cos(a) + y * sin(a)) / side
            val v = (y * cos(a) - x * sin(a)) / side
            return when {
                abs(u) >= 0.4999 || abs(v) >= 0.4999 -> around
                abs(u) < 0.095 && abs(v) < 0.095 -> 20 // the logo
                else -> code[((v + 0.5) * size).toInt() * size + ((u + 0.5) * size).toInt()].toInt() and 255
            }
        }
        return ByteArray(STRIDE * HEIGHT) { i ->
            val x = i % STRIDE - WIDTH / 2.0
            val y = i / STRIDE - HEIGHT / 2.0
            var sum = 0
            for (dx in 0..3) for (dy in 0..3) sum += at(x + dx / 4.0, y + dy / 4.0)
            (sum / 16 + random.nextGaussian() * 8).toInt().coerceIn(0, 255).toByte()
        }
    }

    @Test fun readsTheCodeOfTheMac() {
        for (side in listOf(220, 300, 440)) for (degrees in listOf(0.0, 7.0, 90.0, 180.0)) for (around in listOf(30, 235)) {
            val text = assertNotNull(QrReader { }.read(frame(side, degrees, around), STRIDE, WIDTH, HEIGHT), "$side px, $degrees°, around: $around")
            assertEquals("Test Mac", ProtoBackend.parseInvite(text).desktopName)
        }
    }

    @Test fun anEmptyFrameIsNotAnError() = assertNull(QrReader { }.read(ByteArray(STRIDE * HEIGHT), STRIDE, WIDTH, HEIGHT))

    private companion object {
        const val WIDTH = 640
        const val HEIGHT = 480
        const val STRIDE = 704
    }
}
