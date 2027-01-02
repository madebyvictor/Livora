package dev.livora.core.pipeline.impl

import android.media.MediaCodec
import android.media.MediaFormat
import android.util.Log
import com.pedro.common.ConnectChecker
import com.pedro.rtmp.rtmp.RtmpClient
import dev.livora.core.pipeline.MuxerConnectionException
import dev.livora.core.pipeline.MuxerWriteException
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.pipeline.StreamMuxer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

private const val TAG = "[LivoraRtmp]"

/**
 * RTMP / RTMPS implementation of [StreamMuxer] using pedroSG94's RootEncoder 2.4.8 transport.
 *
 * Only uses the library's RTMP/RTMPS socket & FLV packetizer -- capture and encoding stay
 * in Livora's own MediaProjection -> OpenGL -> MediaCodec pipeline.
 *
 * Safety & protocol guarantees:
 * - Stream keys are NEVER written to logs (all URLs are redacted after the last '/').
 * - Video resolution, FPS, audio config, and SPS/PPS are cached and reapplied cleanly
 *   whether they arrive before or after connect() (including on reconnects).
 * - Video frames are gated until SPS/PPS have been delivered to RtmpClient so ingest
 *   servers never receive malformed frames without an AVC sequence header.
 */
class RtmpStreamMuxer(
    private val onConnectionEvent: (RtmpConnectionEvent) -> Unit
) : StreamMuxer {

    @Volatile private var rtmpClient: RtmpClient? = null
    @Volatile private var activeRelay: RtmpTlsRelay? = null
    private val connectGeneration = AtomicLong(0L)
    private val _isConnected = AtomicBoolean(false)
    private val videoInfoSet = AtomicBoolean(false)
    private val audioInfoSet = AtomicBoolean(false)
    private val sentFirstKeyframe = AtomicBoolean(false)
    private val loggedFirstVideo = AtomicBoolean(false)
    private val loggedFirstAudio = AtomicBoolean(false)
    private val configLock = Any()
    private val clientLock = Any()
    private val ptsLock = Any()
    private var sessionOriginWallUs: Long = 0L
    private var videoBaseRawUs: Long = -1L
    private var videoBaseOutUs: Long = 0L
    private var lastVideoPtsUs: Long = -1L
    private var audioBaseRawUs: Long = -1L
    private var audioBaseOutUs: Long = 0L
    private var lastAudioPtsUs: Long = -1L
    private var lastSyncLogMs: Long = 0L

    // Cached stream metadata so connect()/reconnect() always applies complete headers
    private var pendingWidth: Int = 0
    private var pendingHeight: Int = 0
    private var pendingFps: Int = 0
    private var pendingSampleRate: Int = 0
    private var pendingIsStereo: Boolean = true
    private var pendingSps: ByteArray? = null
    private var pendingPps: ByteArray? = null

    override val isConnected: Boolean get() = _isConnected.get()

    private fun makeChecker(gen: Long): ConnectChecker = object : ConnectChecker {
        override fun onConnectionStarted(url: String) {
            if (connectGeneration.get() != gen) return
            Log.i(TAG, "[INFO] RTMP connecting to ${redactUrl(url)}")
        }

        override fun onConnectionSuccess() {
            if (connectGeneration.get() != gen) return
            _isConnected.set(true)
            Log.i(TAG, "[PASS] RTMP connected")
            onConnectionEvent(RtmpConnectionEvent.Connected)
        }

        override fun onConnectionFailed(reason: String) {
            if (connectGeneration.get() != gen) return
            _isConnected.set(false)
            val safeReason = redactEmbeddedUrls(reason)
            Log.w(TAG, "[WARN] RTMP connection failed: $safeReason")
            onConnectionEvent(RtmpConnectionEvent.Failed(safeReason))
        }

        override fun onNewBitrate(bitrate: Long) {
            if (connectGeneration.get() != gen) return
            onConnectionEvent(RtmpConnectionEvent.BitrateUpdate(bitrate))
        }

        override fun onDisconnect() {
            if (connectGeneration.get() != gen) return
            _isConnected.set(false)
            Log.w(TAG, "[WARN] RTMP disconnected")
            onConnectionEvent(RtmpConnectionEvent.Disconnected)
        }

        override fun onAuthError() {
            if (connectGeneration.get() != gen) return
            _isConnected.set(false)
            Log.e(TAG, "[FAIL] RTMP auth error -- stream key rejected")
            onConnectionEvent(RtmpConnectionEvent.AuthRejected)
        }

        override fun onAuthSuccess() {
            if (connectGeneration.get() != gen) return
            Log.i(TAG, "[INFO] RTMP auth success")
        }
    }

    override suspend fun connect(destination: StreamDestination): Unit = withContext(Dispatchers.IO) {
        val endpoint = destination as? StreamDestination.RtmpEndpoint
            ?: throw MuxerConnectionException("RtmpStreamMuxer requires an RtmpEndpoint destination")

        val cleanBase = endpoint.url.trim().trimEnd('/')
        val cleanKey = endpoint.streamKey.trim().trimStart('/')
        if (!cleanBase.startsWith("rtmp://", ignoreCase = true) &&
            !cleanBase.startsWith("rtmps://", ignoreCase = true)
        ) {
            throw MuxerConnectionException("Invalid RTMP URL scheme. Use rtmp:// or rtmps://")
        }
        if (cleanKey.isBlank()) {
            throw MuxerConnectionException("Stream key is empty")
        }

        val parsed = try {
            ParsedRtmpEndpoint.parse(cleanBase)
        } catch (e: Exception) {
            throw MuxerConnectionException(e.message ?: "Invalid RTMP URL")
        }
        val (gen, oldRelay, client) = synchronized(clientLock) {
            val g = connectGeneration.incrementAndGet()
            val prevRelay = activeRelay
            activeRelay = null
            val c = RtmpClient(makeChecker(g)).apply {
                // Disable per-packet INFO logs (~100 lines/s) to cut logcat IPC and CPU overhead.
                setLogs(false)
            }
            rtmpClient = c
            videoInfoSet.set(false)
            audioInfoSet.set(false)
            sentFirstKeyframe.set(false)
            loggedFirstVideo.set(false)
            loggedFirstAudio.set(false)
            synchronized(ptsLock) {
                sessionOriginWallUs = 0L
                videoBaseRawUs = -1L
                videoBaseOutUs = 0L
                lastVideoPtsUs = -1L
                audioBaseRawUs = -1L
                audioBaseOutUs = 0L
                lastAudioPtsUs = -1L
                lastSyncLogMs = 0L
            }
            applyCachedConfig(c)
            Triple(g, prevRelay, c)
        }
        runCatching { oldRelay?.close() }

        if (connectGeneration.get() != gen) return@withContext
        Log.i(TAG, "[INFO] Connecting to ${redactUrl(cleanBase)}/[REDACTED]")

        val relay = try {
            RtmpTlsRelay.open(
                endpoint = parsed,
                isCancelled = { connectGeneration.get() != gen }
            )
        } catch (e: Exception) {
            if (connectGeneration.get() != gen) return@withContext
            val safeMsg = redactEmbeddedUrls(e.message ?: "Could not connect to ${parsed.host}:${parsed.port}")
            Log.e(TAG, "[FAIL] RTMP Happy-Eyeballs connect failed: $safeMsg")
            throw MuxerConnectionException(safeMsg, e)
        }

        val stillCurrent = synchronized(clientLock) {
            if (connectGeneration.get() == gen && rtmpClient === client) {
                activeRelay = relay
                true
            } else {
                false
            }
        }
        if (!stillCurrent) {
            runCatching { relay.close() }
            return@withContext
        }

        client.connect(relay.localUrlForKey(cleanKey))
        if (connectGeneration.get() != gen) {
            runCatching { client.disconnect() }
            runCatching { relay.close() }
        }
    }

    fun setVideoResolution(width: Int, height: Int, fps: Int) {
        synchronized(clientLock) {
            synchronized(configLock) {
                pendingWidth = width
                pendingHeight = height
                pendingFps = fps
                rtmpClient?.let { client ->
                    client.setVideoResolution(width, height)
                    client.setFps(fps)
                }
            }
        }
        Log.i(TAG, "[INFO] RTMP video resolution set: ${width}x${height} @ ${fps}fps")
    }

    fun setAudioInfo(sampleRate: Int, isStereo: Boolean) {
        synchronized(clientLock) {
            synchronized(configLock) {
                pendingSampleRate = sampleRate
                pendingIsStereo = isStereo
                rtmpClient?.let { client ->
                    client.setAudioInfo(sampleRate, isStereo)
                    audioInfoSet.set(true)
                }
            }
        }
        Log.i(TAG, "[INFO] RTMP audio info set: ${sampleRate}Hz stereo=$isStereo")
    }

    /**
     * Set raw H.264 SPS and PPS NAL units (without Annex-B start codes).
     */
    fun setVideoInfo(sps: ByteArray, pps: ByteArray) {
        val cleanSps = stripStartCode(sps)
        val cleanPps = stripStartCode(pps)
        if (cleanSps.isEmpty() || cleanPps.isEmpty()) return
        synchronized(clientLock) {
            synchronized(configLock) {
                pendingSps = cleanSps.copyOf()
                pendingPps = cleanPps.copyOf()
                rtmpClient?.let { client ->
                    client.setVideoInfo(
                        ByteBuffer.wrap(cleanSps.copyOf()),
                        ByteBuffer.wrap(cleanPps.copyOf()),
                        ByteBuffer.allocate(0)
                    )
                    videoInfoSet.set(true)
                }
            }
        }
        Log.i(TAG, "[INFO] RTMP H.264 SPS/PPS set (sps=${cleanSps.size}B pps=${cleanPps.size}B)")
    }

    /**
     * Extract H.264 SPS (`csd-0`) and PPS (`csd-1`) from a MediaCodec output [MediaFormat].
     * Handles both separate csd-0/csd-1 buffers and combined Annex-B csd-0 buffers.
     */
    fun setVideoInfoFromFormat(format: MediaFormat) {
        val csd0 = readByteBuffer(format, "csd-0")
        val csd1 = readByteBuffer(format, "csd-1")
        when {
            csd0 != null && csd1 != null -> setVideoInfo(csd0, csd1)
            csd0 != null -> setVideoInfoFromAnnexB(csd0)
        }
    }

    /**
     * Parse H.264 SPS (NAL type 7) and PPS (NAL type 8) from an Annex-B codec-config buffer.
     */
    fun setVideoInfoFromAnnexB(data: ByteArray) {
        val nals = splitAnnexBNals(data)
        var sps: ByteArray? = null
        var pps: ByteArray? = null
        for (nal in nals) {
            if (nal.isEmpty()) continue
            val nalType = nal[0].toInt() and 0x1F
            when (nalType) {
                7 -> sps = nal
                8 -> pps = nal
            }
        }
        if (sps != null && pps != null) {
            setVideoInfo(sps, pps)
        }
    }

    private fun applyCachedConfig(client: RtmpClient) {
        synchronized(configLock) {
            if (pendingWidth > 0 && pendingHeight > 0) {
                client.setVideoResolution(pendingWidth, pendingHeight)
            }
            if (pendingFps > 0) {
                client.setFps(pendingFps)
            }
            if (pendingSampleRate > 0) {
                client.setAudioInfo(pendingSampleRate, pendingIsStereo)
                audioInfoSet.set(true)
            }
            val sps = pendingSps
            val pps = pendingPps
            if (sps != null && pps != null && sps.isNotEmpty() && pps.isNotEmpty()) {
                client.setVideoInfo(
                    ByteBuffer.wrap(sps.copyOf()),
                    ByteBuffer.wrap(pps.copyOf()),
                    ByteBuffer.allocate(0)
                )
                videoInfoSet.set(true)
            }
        }
    }

    override suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    ) {
        val client = synchronized(clientLock) { rtmpClient } ?: return
        if (!_isConnected.get() || !videoInfoSet.get()) return
        // Always start YouTube/Kick/Twitch FLV ingest cleanly on an IDR keyframe.
        if (!sentFirstKeyframe.get()) {
            if (!isKeyFrame) return
            sentFirstKeyframe.set(true)
        }
        val rebasedPtsUs = rebasePtsUs(isVideo = true, rawPtsUs = presentationTimeUs)
        try {
            val buf = ByteBuffer.wrap(data)
            val info = MediaCodec.BufferInfo().apply {
                offset = 0
                size = data.size
                this.presentationTimeUs = rebasedPtsUs
                flags = if (isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            }
            if (loggedFirstVideo.compareAndSet(false, true)) {
                Log.i(TAG, "[PASS] First RTMP video IDR sent: size=${data.size}B ptsUs=$rebasedPtsUs (rawPtsUs=$presentationTimeUs)")
            }
            synchronized(clientLock) {
                if (rtmpClient === client) client.sendVideo(buf, info)
            }
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] RTMP video write error: ${e.message}")
            throw MuxerWriteException("RTMP video write failed", e)
        }
    }

    override suspend fun writeAudio(data: ByteArray, presentationTimeUs: Long) {
        val client = synchronized(clientLock) { rtmpClient } ?: return
        if (!_isConnected.get() || !audioInfoSet.get()) return
        // Hold initial audio until the first video IDR arrives so A/V start together at ~0 ms.
        if (!sentFirstKeyframe.get()) return
        val rebasedPtsUs = rebasePtsUs(isVideo = false, rawPtsUs = presentationTimeUs)
        runCatching {
            val buf = ByteBuffer.wrap(data)
            val info = MediaCodec.BufferInfo().apply {
                offset = 0
                size = data.size
                this.presentationTimeUs = rebasedPtsUs
            }
            if (loggedFirstAudio.compareAndSet(false, true)) {
                Log.i(TAG, "[PASS] First RTMP audio frame sent: size=${data.size}B ptsUs=$rebasedPtsUs (rawPtsUs=$presentationTimeUs)")
            }
            synchronized(clientLock) {
                if (rtmpClient === client) client.sendAudio(buf, info)
            }
        }
    }

    /**
     * Preserve exact hardware/sample-accurate PTS deltas while rebasing both video
     * (CLOCK_MONOTONIC) and audio (0-based AAC sample counter) onto one shared 0-based
     * session clock. Eliminates BOTH the 112-hour offset AND coroutine arrival jitter
     * that causes rhythmic "railway track" audio stuttering.
     */
    private fun rebasePtsUs(isVideo: Boolean, rawPtsUs: Long): Long = synchronized(ptsLock) {
        val nowUs = System.nanoTime() / 1000L
        if (sessionOriginWallUs == 0L) {
            sessionOriginWallUs = nowUs
        }
        val wallRelUs = (nowUs - sessionOriginWallUs).coerceAtLeast(0L)

        if (isVideo) {
            if (videoBaseRawUs < 0L || rawPtsUs < videoBaseRawUs) {
                videoBaseRawUs = rawPtsUs
                videoBaseOutUs = if (lastVideoPtsUs >= 0L) lastVideoPtsUs + 16_667L else wallRelUs
            } else if (lastVideoPtsUs >= 0L && (videoBaseOutUs + (rawPtsUs - videoBaseRawUs) - lastVideoPtsUs) > 60_000_000L) {
                videoBaseRawUs = rawPtsUs
                videoBaseOutUs = lastVideoPtsUs + 16_667L
            }
            var pts = (videoBaseOutUs + (rawPtsUs - videoBaseRawUs)).coerceAtLeast(0L)
            if (lastVideoPtsUs >= 0L && pts <= lastVideoPtsUs) {
                pts = lastVideoPtsUs + 1_000L
            }
            lastVideoPtsUs = pts
            pts
        } else {
            if (audioBaseRawUs < 0L) {
                // Share the exact CLOCK_MONOTONIC origin with video when both are in the same domain.
                if (videoBaseRawUs >= 0L && kotlin.math.abs(rawPtsUs - videoBaseRawUs) < 10_000_000L) {
                    audioBaseRawUs = videoBaseRawUs
                    audioBaseOutUs = videoBaseOutUs
                } else {
                    audioBaseRawUs = rawPtsUs
                    audioBaseOutUs = if (lastAudioPtsUs >= 0L) lastAudioPtsUs + 21_333L else wallRelUs
                }
            } else if (rawPtsUs < audioBaseRawUs) {
                audioBaseRawUs = rawPtsUs
                audioBaseOutUs = if (lastAudioPtsUs >= 0L) lastAudioPtsUs + 21_333L else wallRelUs
            } else if (lastAudioPtsUs >= 0L && (audioBaseOutUs + (rawPtsUs - audioBaseRawUs) - lastAudioPtsUs) > 60_000_000L) {
                audioBaseRawUs = rawPtsUs
                audioBaseOutUs = lastAudioPtsUs + 21_333L
            }
            var pts = (audioBaseOutUs + (rawPtsUs - audioBaseRawUs)).coerceAtLeast(0L)
            if (lastAudioPtsUs >= 0L && pts <= lastAudioPtsUs) {
                pts = lastAudioPtsUs + 1_000L
            }
            lastAudioPtsUs = pts
            val nowMs = nowUs / 1000L
            if (lastVideoPtsUs >= 0L && nowMs - lastSyncLogMs >= 10_000L) {
                lastSyncLogMs = nowMs
                Log.i(TAG, "[INFO] RTMP sync: vPtsMs=${lastVideoPtsUs / 1000L} aPtsMs=${pts / 1000L} avDiffMs=${(pts - lastVideoPtsUs) / 1000L}")
            }
            pts
        }
    }

    override suspend fun disconnect(): Unit = withContext(Dispatchers.IO) {
        val (oldClient, oldRelay) = synchronized(clientLock) {
            connectGeneration.incrementAndGet()
            _isConnected.set(false)
            videoInfoSet.set(false)
            audioInfoSet.set(false)
            sentFirstKeyframe.set(false)
            synchronized(ptsLock) {
                sessionOriginWallUs = 0L
                videoBaseRawUs = -1L
                videoBaseOutUs = 0L
                lastVideoPtsUs = -1L
                audioBaseRawUs = -1L
                audioBaseOutUs = 0L
                lastAudioPtsUs = -1L
            }
            val c = rtmpClient
            val r = activeRelay
            rtmpClient = null
            activeRelay = null
            c to r
        }
        runCatching { oldRelay?.close() }
        runCatching { oldClient?.disconnect() }
        Log.i(TAG, "[INFO] RTMP disconnected cleanly")
    }

    companion object {
        private val RTMP_URL_REGEX = Regex("rtmps?://\\S+", RegexOption.IGNORE_CASE)

        fun redactUrl(url: String): String {
            val trimmed = url.trim().trimEnd('/')
            val schemeEnd = trimmed.indexOf("://")
            if (schemeEnd < 0) {
                val lastSlash = trimmed.lastIndexOf('/')
                return if (lastSlash > 0) "${trimmed.substring(0, lastSlash)}/[REDACTED]" else trimmed
            }
            val appSlash = trimmed.indexOf('/', schemeEnd + 3)
            if (appSlash < 0) return trimmed
            val keySlash = trimmed.indexOf('/', appSlash + 1)
            return if (keySlash >= 0) "${trimmed.substring(0, keySlash)}/[REDACTED]" else trimmed
        }

        fun redactEmbeddedUrls(text: String): String =
            RTMP_URL_REGEX.replace(text) { match -> redactUrl(match.value) }

        private fun readByteBuffer(format: MediaFormat, key: String): ByteArray? {
            if (!format.containsKey(key)) return null
            val buf = format.getByteBuffer(key) ?: return null
            val dup = buf.duplicate()
            val out = ByteArray(dup.remaining())
            dup.get(out)
            return out.takeIf { it.isNotEmpty() }
        }

        private fun stripStartCode(data: ByteArray): ByteArray {
            return when {
                data.size >= 4 && data[0] == 0.toByte() && data[1] == 0.toByte() &&
                    data[2] == 0.toByte() && data[3] == 1.toByte() -> data.copyOfRange(4, data.size)
                data.size >= 3 && data[0] == 0.toByte() && data[1] == 0.toByte() &&
                    data[2] == 1.toByte() -> data.copyOfRange(3, data.size)
                else -> data
            }
        }

        private fun splitAnnexBNals(data: ByteArray): List<ByteArray> {
            val starts = mutableListOf<Pair<Int, Int>>() // (startIdx, headerLen)
            var i = 0
            while (i + 3 <= data.size) {
                if (i + 4 <= data.size &&
                    data[i] == 0.toByte() && data[i + 1] == 0.toByte() &&
                    data[i + 2] == 0.toByte() && data[i + 3] == 1.toByte()
                ) {
                    starts.add(i to 4)
                    i += 4
                } else if (data[i] == 0.toByte() && data[i + 1] == 0.toByte() &&
                    data[i + 2] == 1.toByte()
                ) {
                    starts.add(i to 3)
                    i += 3
                } else {
                    i++
                }
            }
            if (starts.isEmpty()) return listOf(data)
            val result = mutableListOf<ByteArray>()
            for (idx in starts.indices) {
                val (startPos, headerLen) = starts[idx]
                val payloadStart = startPos + headerLen
                val payloadEnd = if (idx + 1 < starts.size) starts[idx + 1].first else data.size
                if (payloadEnd > payloadStart) {
                    result.add(data.copyOfRange(payloadStart, payloadEnd))
                }
            }
            return result
        }
    }
}

sealed class RtmpConnectionEvent {
    data object Connected : RtmpConnectionEvent()
    data class Failed(val reason: String) : RtmpConnectionEvent()
    data object Disconnected : RtmpConnectionEvent()
    data object AuthRejected : RtmpConnectionEvent()
    data class BitrateUpdate(val bitrateBps: Long) : RtmpConnectionEvent()
}
