package dev.livora.core.pipeline.impl

import android.util.Log
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.nio.charset.StandardCharsets
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SNIHostName
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocket

private const val TAG = "[LivoraRtmpRelay]"

/**
 * Parsed RTMP/RTMPS endpoint safe for hostnames, IPv4, and bracketed IPv6 literals.
 */
data class ParsedRtmpEndpoint(
    val scheme: String,
    val host: String,
    val port: Int,
    val useTls: Boolean,
    val rawPath: String,
    val rawQuery: String,
    val authorityForUrl: String
) {
    val originPrefix: String
        get() = "$scheme://$authorityForUrl"

    companion object {
        fun parse(rawBaseUrl: String): ParsedRtmpEndpoint {
            val trimmed = rawBaseUrl.trim().trimEnd('/')
            val uri = try {
                URI(trimmed)
            } catch (e: Exception) {
                throw IOException("Invalid RTMP URL: ${e.message}", e)
            }
            val scheme = uri.scheme?.lowercase()
                ?: throw IOException("Invalid RTMP URL scheme. Use rtmp:// or rtmps://")
            if (scheme != "rtmp" && scheme != "rtmps") {
                throw IOException("Invalid RTMP URL scheme '$scheme'. Use rtmp:// or rtmps://")
            }
            val useTls = scheme == "rtmps"
            val rawHost = uri.host?.takeIf { it.isNotBlank() }
                ?: throw IOException("RTMP URL is missing a hostname")
            val host = rawHost.trimStart('[').trimEnd(']')
            val defaultPort = if (useTls) 443 else 1935
            val port = if (uri.port > 0) uri.port else defaultPort
            val bracketHost = if (host.contains(':') && !host.startsWith('[')) "[$host]" else host
            val authority = if (uri.port > 0) "$bracketHost:${uri.port}" else bracketHost
            val rawPath = uri.rawPath.orEmpty().trimEnd('/')
            val rawQuery = uri.rawQuery?.takeIf { it.isNotBlank() }?.let { "?$it" }.orEmpty()
            return ParsedRtmpEndpoint(
                scheme = scheme,
                host = host,
                port = port,
                useTls = useTls,
                rawPath = rawPath,
                rawQuery = rawQuery,
                authorityForUrl = authority
            )
        }
    }
}

/**
 * Localhost Happy-Eyeballs (RFC 8305) TCP/TLS relay for RootEncoder 2.4.8's RtmpClient.
 *
 * RootEncoder 2.4.8 calls TLSSocketFactory.createSocket(host, port) directly without a connect
 * timeout or IPv6-to-IPv4 fallback. On dual-stack Wi-Fi networks with broken IPv6 routes,
 * YouTube and Kick RTMPS stall for ~40s before falling back to IPv4, causing the session
 * watchdog to abort.
 *
 * This relay:
 * 1. Connects upstream first using Happy-Eyeballs (staggered IPv6 + IPv4 race, 8s total cap).
 * 2. Wraps TLS with proper SNI and HTTPS endpoint certificate verification.
 * 3. Exposes a loopback-only single-accept socket so RtmpClient connects in <1 ms over plain TCP.
 * 4. Rewrites the tcUrl prefix inside the initial AMF0 connect command back to the real host
 *    and port, then switches to raw streaming copy for the remainder of the session.
 * 5. Supports instant cancellation via close() even while TCP SYN or TLS handshake is in flight.
 */
class RtmpTlsRelay private constructor(
    private val endpoint: ParsedRtmpEndpoint,
    private val serverSocket: ServerSocket,
    private val upstreamSocket: Socket,
    private val inFlightSockets: MutableSet<Socket>
) : Closeable {

    val localPort: Int = serverSocket.localPort

    private val closed = AtomicBoolean(false)
    @Volatile private var localSocket: Socket? = null

    fun localUrlForKey(cleanKey: String): String {
        return "rtmp://127.0.0.1:$localPort${endpoint.rawPath}/$cleanKey${endpoint.rawQuery}"
    }

    private fun startPumpLoop() {
        val acceptThread = Thread({
            val local = try {
                serverSocket.accept()
            } catch (e: IOException) {
                if (!closed.get()) {
                    Log.w(TAG, "[WARN] Local RTMP relay accept failed: ${e.message}")
                }
                close()
                return@Thread
            } finally {
                runCatching { serverSocket.close() }
            }

            if (closed.get()) {
                runCatching { local.close() }
                return@Thread
            }

            localSocket = local
            Log.i(TAG, "[INFO] Local RTMP relay accepted client on 127.0.0.1:$localPort")
            runCatching {
                local.tcpNoDelay = true
                local.receiveBufferSize = 256 * 1024
                local.sendBufferSize = 64 * 1024
            }

            val upThread = Thread({
                pumpLocalToUpstream(local, upstreamSocket)
            }, "livora-rtmp-relay-up").apply { isDaemon = true }

            val downThread = Thread({
                pumpUpstreamToLocal(upstreamSocket, local)
            }, "livora-rtmp-relay-down").apply { isDaemon = true }

            upThread.start()
            downThread.start()
        }, "livora-rtmp-relay-accept").apply { isDaemon = true }
        acceptThread.start()
    }

    private fun pumpLocalToUpstream(local: Socket, upstream: Socket) {
        try {
            val input = BufferedInputStream(local.getInputStream(), 32 * 1024)
            val output = BufferedOutputStream(upstream.getOutputStream(), 32 * 1024)

            // RTMP handshake: forward C0+C1 (1537 bytes) and C2 (1536 bytes) immediately.
            copyExactAndFlush(input, output, 1537)
            copyExactAndFlush(input, output, 1536)

            // Rewrite tcUrl inside the initial AMF0 connect command, if present.
            rewriteInitialConnectTcUrl(
                input = input,
                output = output,
                localOrigin = "rtmp://127.0.0.1:$localPort",
                remoteOrigin = endpoint.originPrefix
            )
            output.flush()

            // Pure streaming copy with coalesced flushes for minimal latency.
            val buf = ByteArray(32 * 1024)
            while (!closed.get()) {
                val n = input.read(buf)
                if (n < 0) break
                output.write(buf, 0, n)
                if (input.available() == 0) {
                    output.flush()
                }
            }
            output.flush()
        } catch (e: IOException) {
            if (!closed.get()) {
                Log.w(TAG, "[WARN] RTMP relay uplink closed: ${e.message}")
            }
        } finally {
            close()
        }
    }

    private fun pumpUpstreamToLocal(upstream: Socket, local: Socket) {
        try {
            val input = BufferedInputStream(upstream.getInputStream(), 16 * 1024)
            val output = BufferedOutputStream(local.getOutputStream(), 16 * 1024)
            val buf = ByteArray(16 * 1024)
            while (!closed.get()) {
                val n = input.read(buf)
                if (n < 0) break
                output.write(buf, 0, n)
                output.flush()
            }
            output.flush()
        } catch (e: IOException) {
            if (!closed.get()) {
                Log.w(TAG, "[WARN] RTMP relay downlink closed: ${e.message}")
            }
        } finally {
            close()
        }
    }

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        runCatching { serverSocket.close() }
        runCatching { localSocket?.close() }
        runCatching { upstreamSocket.close() }
        synchronized(inFlightSockets) {
            for (s in inFlightSockets) {
                runCatching { s.close() }
            }
            inFlightSockets.clear()
        }
    }

    companion object {
        private const val CONNECT_TIMEOUT_MS = 8_000L
        private const val ATTEMPT_TIMEOUT_MS = 3_000
        private const val DUAL_STACK_STAGGER_MS = 150L
        private const val NEXT_ATTEMPT_DELAY_MS = 250L
        private const val MAX_CANDIDATES = 8
        private const val DEFAULT_RTMP_CHUNK_SIZE = 128

        private val TC_URL_KEY_PREFIX = byteArrayOf(
            0x00, 0x05,
            't'.code.toByte(), 'c'.code.toByte(), 'U'.code.toByte(), 'r'.code.toByte(), 'l'.code.toByte(),
            0x02
        )

        /**
         * Opens a Happy-Eyeballs upstream TCP/TLS connection and starts a loopback relay.
         * Throws [IOException] promptly on DNS, connect, timeout, or TLS errors.
         */
        fun open(
            endpoint: ParsedRtmpEndpoint,
            isCancelled: () -> Boolean = { false }
        ): RtmpTlsRelay {
            val inFlight = Collections.synchronizedSet(mutableSetOf<Socket>())
            val startMs = System.nanoTime() / 1_000_000L

            val upstream = connectUpstream(endpoint, inFlight, isCancelled)
            val elapsedMs = (System.nanoTime() / 1_000_000L) - startMs
            val addrStr = upstream.inetAddress?.hostAddress ?: "unknown"
            val fam = if (upstream.inetAddress is Inet6Address) "IPv6" else "IPv4"
            Log.i(TAG, "[PASS] RTMP upstream connected via $fam ($addrStr:${endpoint.port}, tls=${endpoint.useTls}) in ${elapsedMs}ms")

            val server = try {
                // Always bind explicit IPv4 127.0.0.1: Android's InetAddress.getLoopbackAddress()
                // returns IPv6 ::1, which causes ECONNREFUSED when RtmpClient connects to 127.0.0.1.
                val ipv4Loopback = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
                ServerSocket(0, 4, ipv4Loopback).apply {
                    soTimeout = 5_000
                }
            } catch (e: IOException) {
                runCatching { upstream.close() }
                throw e
            }

            return RtmpTlsRelay(endpoint, server, upstream, inFlight).also {
                it.startPumpLoop()
            }
        }

        private fun connectUpstream(
            endpoint: ParsedRtmpEndpoint,
            inFlight: MutableSet<Socket>,
            isCancelled: () -> Boolean
        ): Socket {
            if (isCancelled()) throw IOException("Connection cancelled")

            val addresses = try {
                InetAddress.getAllByName(endpoint.host)
            } catch (e: Exception) {
                throw IOException("DNS lookup failed for ${endpoint.host}: ${e.message}", e)
            }
            if (addresses.isEmpty()) {
                throw IOException("No addresses resolved for ${endpoint.host}")
            }
            if (isCancelled()) throw IOException("Connection cancelled")

            val candidates = buildHappyEyeballsOrder(addresses)
            val tcpWinner = raceTcpConnect(
                host = endpoint.host,
                port = endpoint.port,
                candidates = candidates,
                inFlight = inFlight,
                isCancelled = isCancelled
            )

            try {
                tcpWinner.tcpNoDelay = true
                tcpWinner.sendBufferSize = 256 * 1024
                tcpWinner.receiveBufferSize = 64 * 1024
                tcpWinner.keepAlive = true
            } catch (_: Exception) {}

            if (!endpoint.useTls) {
                tcpWinner.soTimeout = 0
                return tcpWinner
            }

            if (isCancelled()) {
                runCatching { tcpWinner.close() }
                throw IOException("Connection cancelled")
            }

            return wrapTls(tcpWinner, endpoint.host, endpoint.port)
        }

        internal fun buildHappyEyeballsOrder(addresses: Array<InetAddress>): List<InetAddress> {
            val ipv6 = addresses.filterIsInstance<Inet6Address>()
            val ipv4 = addresses.filterIsInstance<Inet4Address>()
            val ordered = mutableListOf<InetAddress>()
            val maxPairs = maxOf(ipv6.size, ipv4.size)
            for (i in 0 until maxPairs) {
                if (i < ipv6.size) ordered.add(ipv6[i])
                if (i < ipv4.size) ordered.add(ipv4[i])
                if (ordered.size >= MAX_CANDIDATES) break
            }
            return ordered.take(MAX_CANDIDATES)
        }

        private fun raceTcpConnect(
            host: String,
            port: Int,
            candidates: List<InetAddress>,
            inFlight: MutableSet<Socket>,
            isCancelled: () -> Boolean
        ): Socket {
            val winner = AtomicReference<Socket?>(null)
            val lastError = AtomicReference<IOException?>(null)
            val doneLatch = CountDownLatch(1)
            val remainingCount = java.util.concurrent.atomic.AtomicInteger(candidates.size)
            val executor = Executors.newCachedThreadPool { r ->
                Thread(r, "livora-rtmp-he").apply { isDaemon = true }
            }
            val deadlineMs = System.nanoTime() / 1_000_000L + CONNECT_TIMEOUT_MS

            fun closeAllExcept(keep: Socket?) {
                val snapshot = synchronized(inFlight) {
                    val list = inFlight.toList()
                    inFlight.clear()
                    list
                }
                for (s in snapshot) {
                    if (s !== keep) runCatching { s.close() }
                }
            }

            try {
                for ((idx, addr) in candidates.withIndex()) {
                    if (isCancelled() || winner.get() != null) break
                    val nowMs = System.nanoTime() / 1_000_000L
                    val remainingMs = deadlineMs - nowMs
                    if (remainingMs <= 0L) break

                    if (idx > 0) {
                        val staggerMs = if (idx == 1) DUAL_STACK_STAGGER_MS else NEXT_ATTEMPT_DELAY_MS
                        val waitMs = minOf(staggerMs, remainingMs)
                        if (doneLatch.await(waitMs, TimeUnit.MILLISECONDS)) break
                        if (isCancelled() || winner.get() != null) break
                    }

                    val attemptTimeout = minOf(ATTEMPT_TIMEOUT_MS.toLong(), (deadlineMs - System.nanoTime() / 1_000_000L).coerceAtLeast(1L)).toInt()
                    executor.execute {
                        val socket = Socket()
                        if (isCancelled() || winner.get() != null) {
                            runCatching { socket.close() }
                            if (remainingCount.decrementAndGet() == 0) doneLatch.countDown()
                            return@execute
                        }
                        inFlight.add(socket)
                        try {
                            socket.connect(InetSocketAddress(addr, port), attemptTimeout)
                            if (!isCancelled() && winner.compareAndSet(null, socket)) {
                                inFlight.remove(socket)
                                closeAllExcept(socket)
                                doneLatch.countDown()
                            } else {
                                inFlight.remove(socket)
                                runCatching { socket.close() }
                            }
                        } catch (e: IOException) {
                            inFlight.remove(socket)
                            runCatching { socket.close() }
                            lastError.compareAndSet(null, e)
                            if (remainingCount.decrementAndGet() == 0) doneLatch.countDown()
                        }
                    }
                }

                val waitLeft = (deadlineMs - System.nanoTime() / 1_000_000L).coerceAtLeast(0L)
                if (winner.get() == null && !isCancelled() && waitLeft > 0L) {
                    doneLatch.await(waitLeft, TimeUnit.MILLISECONDS)
                }
            } finally {
                executor.shutdownNow()
            }

            if (isCancelled()) {
                closeAllExcept(null)
                throw IOException("Connection cancelled")
            }

            val won = winner.get()
            if (won != null) return won

            closeAllExcept(null)
            val detail = lastError.get()?.message ?: "timed out"
            throw IOException("Could not reach $host:$port ($detail)")
        }

        private fun wrapTls(tcpSocket: Socket, host: String, port: Int): Socket {
            val sslContext = SSLContext.getInstance("TLS")
            sslContext.init(null, null, null)
            val sslSocket = sslContext.socketFactory.createSocket(tcpSocket, host, port, true) as SSLSocket
            try {
                sslSocket.soTimeout = CONNECT_TIMEOUT_MS.toInt()
                val params = sslSocket.sslParameters
                params.endpointIdentificationAlgorithm = "HTTPS"
                if (!isIpLiteral(host)) {
                    params.serverNames = listOf(SNIHostName(host))
                }
                sslSocket.sslParameters = params
                sslSocket.startHandshake()
                sslSocket.soTimeout = 0
                return sslSocket
            } catch (e: Exception) {
                runCatching { sslSocket.close() }
                runCatching { tcpSocket.close() }
                throw IOException("TLS handshake failed for $host:$port: ${e.message}", e)
            }
        }

        private fun isIpLiteral(host: String): Boolean {
            if (host.contains(':')) return true
            val parts = host.split('.')
            if (parts.size != 4) return false
            return parts.all { p -> p.isNotEmpty() && p.all { it.isDigit() } && p.toInt() in 0..255 }
        }

        private fun copyExactAndFlush(input: InputStream, output: OutputStream, count: Int) {
            val buf = ByteArray(minOf(count, 4096))
            var remaining = count
            while (remaining > 0) {
                val n = input.read(buf, 0, minOf(buf.size, remaining))
                if (n < 0) throw IOException("Unexpected EOF during RTMP handshake")
                output.write(buf, 0, n)
                remaining -= n
            }
            output.flush()
        }

        internal fun rewriteInitialConnectTcUrl(
            input: InputStream,
            output: OutputStream,
            localOrigin: String,
            remoteOrigin: String
        ) {
            val b0 = input.read()
            if (b0 < 0) throw IOException("Unexpected EOF before RTMP connect")
            val fmt = (b0 ushr 6) and 0x03
            val csid = b0 and 0x3F
            if (fmt != 0 || csid !in 2..63) {
                output.write(b0)
                return
            }

            val rest = ByteArray(11)
            readFully(input, rest)
            val bodyLen = ((rest[3].toInt() and 0xFF) shl 16) or
                ((rest[4].toInt() and 0xFF) shl 8) or
                (rest[5].toInt() and 0xFF)
            val msgType = rest[6].toInt() and 0xFF
            val hasExtTs = rest[0] == 0xFF.toByte() && rest[1] == 0xFF.toByte() && rest[2] == 0xFF.toByte()
            val extTs = if (hasExtTs) ByteArray(4).also { readFully(input, it) } else null

            // Only inspect small AMF0 command messages; pass everything else through verbatim.
            if (msgType != 0x14 || bodyLen <= 0 || bodyLen > 4096) {
                output.write(b0)
                output.write(rest)
                if (extTs != null) output.write(extTs)
                return
            }

            val rawWire = ByteArrayOutputStream(bodyLen + 32)
            rawWire.write(b0)
            rawWire.write(rest)
            if (extTs != null) rawWire.write(extTs)

            val body = ByteArray(bodyLen)
            var offset = 0
            while (offset < bodyLen) {
                if (offset > 0 && offset % DEFAULT_RTMP_CHUNK_SIZE == 0) {
                    val cont = input.read()
                    if (cont < 0) throw IOException("Unexpected EOF inside RTMP connect chunk")
                    rawWire.write(cont)
                }
                val toRead = minOf(DEFAULT_RTMP_CHUNK_SIZE - (offset % DEFAULT_RTMP_CHUNK_SIZE), bodyLen - offset)
                val n = input.read(body, offset, toRead)
                if (n < 0) throw IOException("Unexpected EOF inside RTMP connect body")
                rawWire.write(body, offset, n)
                offset += n
            }

            val rewrittenBody = replaceTcUrlInAmf0(body, localOrigin, remoteOrigin)
            if (rewrittenBody == null || rewrittenBody.size > 0xFFFFFF) {
                output.write(rawWire.toByteArray())
                return
            }
            Log.i(TAG, "[INFO] Rewrote RTMP connect tcUrl origin -> $remoteOrigin")

            val newHeader = rest.copyOf()
            newHeader[3] = ((rewrittenBody.size ushr 16) and 0xFF).toByte()
            newHeader[4] = ((rewrittenBody.size ushr 8) and 0xFF).toByte()
            newHeader[5] = (rewrittenBody.size and 0xFF).toByte()

            output.write(b0)
            output.write(newHeader)
            if (extTs != null) output.write(extTs)

            val contHeader = 0xC0 or csid
            var outOffset = 0
            while (outOffset < rewrittenBody.size) {
                if (outOffset > 0) {
                    output.write(contHeader)
                }
                val chunk = minOf(DEFAULT_RTMP_CHUNK_SIZE, rewrittenBody.size - outOffset)
                output.write(rewrittenBody, outOffset, chunk)
                outOffset += chunk
            }
        }

        internal fun replaceTcUrlInAmf0(
            body: ByteArray,
            localOrigin: String,
            remoteOrigin: String
        ): ByteArray? {
            val idx = indexOf(body, TC_URL_KEY_PREFIX)
            if (idx < 0) return null
            val lenPos = idx + TC_URL_KEY_PREFIX.size
            if (lenPos + 2 > body.size) return null
            val oldLen = ((body[lenPos].toInt() and 0xFF) shl 8) or (body[lenPos + 1].toInt() and 0xFF)
            val strStart = lenPos + 2
            if (strStart + oldLen > body.size) return null
            val oldValue = String(body, strStart, oldLen, StandardCharsets.UTF_8)
            if (!oldValue.startsWith(localOrigin)) return null

            val newValue = remoteOrigin + oldValue.substring(localOrigin.length)
            val newBytes = newValue.toByteArray(StandardCharsets.UTF_8)
            if (newBytes.size > 0xFFFF) return null

            val out = ByteArrayOutputStream(body.size - oldLen + newBytes.size)
            out.write(body, 0, lenPos)
            out.write((newBytes.size ushr 8) and 0xFF)
            out.write(newBytes.size and 0xFF)
            out.write(newBytes)
            out.write(body, strStart + oldLen, body.size - (strStart + oldLen))
            return out.toByteArray()
        }

        private fun indexOf(haystack: ByteArray, needle: ByteArray): Int {
            outer@ for (i in 0..(haystack.size - needle.size)) {
                for (j in needle.indices) {
                    if (haystack[i + j] != needle[j]) continue@outer
                }
                return i
            }
            return -1
        }

        private fun readFully(input: InputStream, buf: ByteArray) {
            var offset = 0
            while (offset < buf.size) {
                val n = input.read(buf, offset, buf.size - offset)
                if (n < 0) throw IOException("Unexpected EOF reading RTMP header")
                offset += n
            }
        }
    }
}
