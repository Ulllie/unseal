package app.unseal.kit

import java.io.BufferedInputStream
import java.io.DataInputStream
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.channels.ClosedReceiveChannelException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout

/** Frame transport: one frame is one Noise packet. */
interface FrameTransport {
    suspend fun send(frame: ByteArray)

    /** Throws [UnsealError.ConnectionClosed] at the end. */
    suspend fun receive(): ByteArray
    fun close()
}

internal fun encodeFrame(frame: ByteArray): ByteArray {
    if (frame.size > 65_535) throw UnsealError.ProtocolViolation("frame too large")
    return byteArrayOf((frame.size shr 8).toByte(), frame.size.toByte()) + frame
}

/** Like `withTimeout`, but ends with an error of the kit instead of a cancellation. */
internal suspend fun <T> within(ms: Long, what: String, op: suspend () -> T): T =
    try { withTimeout(ms) { op() } } catch (_: TimeoutCancellationException) { throw UnsealError.Timeout(what) }

/** TCP with u16 BE framing. */
class TcpFrameTransport private constructor(private val socket: Socket) : FrameTransport {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** Filled by a reader of its own: a blocking read cannot be cancelled, waiting for a channel can. */
    private val frames = Channel<ByteArray>(16)

    init {
        scope.launch {
            try {
                val input = DataInputStream(BufferedInputStream(socket.getInputStream()))
                while (true) frames.send(ByteArray(input.readUnsignedShort()).also(input::readFully))
            } catch (_: IOException) {
                frames.close()
            }
        }
    }

    override suspend fun send(frame: ByteArray) = withContext(Dispatchers.IO) {
        val data = encodeFrame(frame)
        try { socket.getOutputStream().write(data) } catch (_: IOException) { throw UnsealError.ConnectionClosed }
    }

    override suspend fun receive(): ByteArray =
        try { frames.receive() } catch (_: ClosedReceiveChannelException) { throw UnsealError.ConnectionClosed }

    override fun close() {
        try { socket.close() } catch (_: IOException) { }
        frames.close()
        scope.cancel()
    }

    companion object {
        /** [newSocket] chooses the network, see `LocalNetwork`. */
        suspend fun connect(address: InetAddress, port: Int, timeoutMs: Int = 3000, newSocket: () -> Socket = ::Socket): TcpFrameTransport =
            withContext(Dispatchers.IO) {
                val s = try { newSocket() } catch (e: IOException) { throw UnsealError.ConnectFailed("нет связи") }
                try {
                    s.tcpNoDelay = true
                    s.connect(InetSocketAddress(address, port), timeoutMs)
                } catch (e: IOException) {
                    s.close()
                    throw UnsealError.ConnectFailed(if (e is SocketTimeoutException) "он не отвечает" else "нет связи")
                }
                TcpFrameTransport(s)
            }
    }
}
