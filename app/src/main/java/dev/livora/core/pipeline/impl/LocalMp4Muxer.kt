package dev.livora.core.pipeline.impl

import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaMuxer
import android.util.Log
import dev.livora.core.pipeline.MuxerConnectionException
import dev.livora.core.pipeline.MuxerWriteException
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.pipeline.StreamMuxer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "[LivoraMp4]"

/**
 * Local MP4 implementation of [StreamMuxer].
 *
 * Receives the same encoded video (and optionally audio) bytes as the RTMP muxer
 * from the same encoder surface — no second encode pass, no extra CPU.
 *
 * Used for full session recording and the replay buffer clip export.
 *
 * Note: [MediaMuxer] requires that we receive the SPS/PPS (codec config frame)
 * before starting to mux — handled in [writeVideo] by deferring start.
 */
class LocalMp4Muxer(private var expectAudio: Boolean = false) : StreamMuxer {

    private var muxer: MediaMuxer? = null
    private var outputPath: String? = null
    private var videoTrack = -1
    private var audioTrack = -1
    private var pendingVideoFormat: MediaFormat? = null
    private var pendingAudioFormat: MediaFormat? = null
    private var wroteAnySample = false
    private var baseOriginWallUs = 0L
    private var videoBaseRawUs = -1L
    private var videoBaseOutUs = 0L
    private var lastVideoPtsUs = -1L
    private var audioBaseRawUs = -1L
    private var audioBaseOutUs = 0L
    private var lastAudioPtsUs = -1L
    private val _isConnected = AtomicBoolean(false)
    @Volatile private var started = false
    private val lock = Any()

    fun setExpectAudio(expect: Boolean) {
        synchronized(lock) {
            expectAudio = expect
            val m = muxer ?: return
            tryStartLocked(m)
        }
    }

    override val isConnected: Boolean get() = _isConnected.get()

    override suspend fun connect(destination: StreamDestination): Unit = withContext(Dispatchers.IO) {
        val file = destination as? StreamDestination.LocalFile
            ?: throw MuxerConnectionException("LocalMp4Muxer requires a LocalFile destination")

        synchronized(lock) {
            muxer = MediaMuxer(file.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            outputPath = file.absolutePath
            wroteAnySample = false
            baseOriginWallUs = 0L
            videoBaseRawUs = -1L
            videoBaseOutUs = 0L
            lastVideoPtsUs = -1L
            audioBaseRawUs = -1L
            audioBaseOutUs = 0L
            lastAudioPtsUs = -1L
            _isConnected.set(true)
            // Replay any encoder formats emitted before async connect() completed!
            pendingVideoFormat?.let { fmt ->
                if (videoTrack < 0) videoTrack = muxer!!.addTrack(fmt)
            }
            pendingAudioFormat?.let { fmt ->
                if (audioTrack < 0) audioTrack = muxer!!.addTrack(fmt)
            }
            muxer?.let { tryStartLocked(it) }
        }
        Log.i(TAG, "[INFO] Local MP4 muxer opened: ${file.absolutePath}")
    }

    override suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    ) = withContext(Dispatchers.IO) {
        synchronized(lock) {
            val m = muxer ?: return@withContext
            if (!_isConnected.get()) return@withContext
            if (!started) {
                Log.w(TAG, "[WARN] MP4 muxer received frame before start -- dropping")
                return@withContext
            }

            try {
                val rebased = rebasePtsLocked(isVideo = true, rawPtsUs = presentationTimeUs)
                val buf = java.nio.ByteBuffer.wrap(data)
                val info = MediaCodec.BufferInfo().apply {
                    offset = 0
                    size = data.size
                    this.presentationTimeUs = rebased
                    flags = if (isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                }
                m.writeSampleData(videoTrack, buf, info)
                wroteAnySample = true
            } catch (e: Exception) {
                throw MuxerWriteException("MP4 video write failed", e)
            }
        }
    }

    override suspend fun writeAudio(data: ByteArray, presentationTimeUs: Long): Unit =
        withContext(Dispatchers.IO) {
            synchronized(lock) {
                val m = muxer ?: return@withContext
                if (!_isConnected.get() || !started || audioTrack < 0) return@withContext
                runCatching {
                    val rebased = rebasePtsLocked(isVideo = false, rawPtsUs = presentationTimeUs)
                    val buf = java.nio.ByteBuffer.wrap(data)
                    val info = MediaCodec.BufferInfo().apply {
                        offset = 0
                        size = data.size
                        this.presentationTimeUs = rebased
                    }
                    m.writeSampleData(audioTrack, buf, info)
                    wroteAnySample = true
                }
            }
            Unit
        }

    private fun rebasePtsLocked(isVideo: Boolean, rawPtsUs: Long): Long {
        val nowUs = System.nanoTime() / 1000L
        if (baseOriginWallUs == 0L) baseOriginWallUs = nowUs
        val wallRelUs = (nowUs - baseOriginWallUs).coerceAtLeast(0L)
        return if (isVideo) {
            if (videoBaseRawUs < 0L || rawPtsUs < videoBaseRawUs) {
                videoBaseRawUs = rawPtsUs
                videoBaseOutUs = if (lastVideoPtsUs >= 0L) lastVideoPtsUs + 16_667L else wallRelUs
            }
            var pts = (videoBaseOutUs + (rawPtsUs - videoBaseRawUs)).coerceAtLeast(0L)
            if (lastVideoPtsUs >= 0L && pts <= lastVideoPtsUs) pts = lastVideoPtsUs + 1_000L
            lastVideoPtsUs = pts
            pts
        } else {
            if (audioBaseRawUs < 0L) {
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
            }
            var pts = (audioBaseOutUs + (rawPtsUs - audioBaseRawUs)).coerceAtLeast(0L)
            if (lastAudioPtsUs >= 0L && pts <= lastAudioPtsUs) pts = lastAudioPtsUs + 1_000L
            lastAudioPtsUs = pts
            pts
        }
    }

    /** Register encoder video output format; starts muxer once all expected tracks are ready. */
    fun setVideoFormat(format: MediaFormat) {
        synchronized(lock) {
            pendingVideoFormat = format
            val m = muxer ?: return
            if (started || videoTrack >= 0) return
            videoTrack = m.addTrack(format)
            tryStartLocked(m)
        }
    }

    /** Register encoder audio output format; starts muxer once all expected tracks are ready. */
    fun setAudioFormat(format: MediaFormat) {
        synchronized(lock) {
            pendingAudioFormat = format
            val m = muxer ?: return
            if (started || audioTrack >= 0) return
            audioTrack = m.addTrack(format)
            tryStartLocked(m)
        }
    }

    private fun tryStartLocked(m: MediaMuxer) {
        if (started || videoTrack < 0) return
        if (expectAudio && audioTrack < 0) return
        runCatching {
            m.start()
            started = true
            Log.i(TAG, "[INFO] MP4 muxer started (video=$videoTrack audio=$audioTrack)")
        }.onFailure { e ->
            Log.e(TAG, "[FAIL] MP4 muxer start failed: ${e.message}", e)
        }
    }

    override suspend fun disconnect(): Unit = withContext(Dispatchers.IO) {
        var failedOrEmptyPath: String? = null
        synchronized(lock) {
            _isConnected.set(false)
            val m = muxer
            val wasStarted = started
            val hadSamples = wroteAnySample
            val path = outputPath
            muxer = null
            outputPath = null
            started = false
            wroteAnySample = false
            videoTrack = -1
            audioTrack = -1
            baseOriginWallUs = 0L
            videoBaseRawUs = -1L
            videoBaseOutUs = 0L
            lastVideoPtsUs = -1L
            audioBaseRawUs = -1L
            audioBaseOutUs = 0L
            lastAudioPtsUs = -1L

            if (m != null) {
                val stopOk = if (wasStarted && hadSamples) {
                    runCatching { m.stop() }.onFailure {
                        Log.w(TAG, "[WARN] MP4 muxer stop failed: ${it.message}")
                    }.isSuccess
                } else {
                    false
                }
                runCatching { m.release() }.onFailure {
                    Log.w(TAG, "[WARN] MP4 muxer release failed: ${it.message}")
                }
                if (!stopOk && path != null) {
                    failedOrEmptyPath = path
                }
            }
        }
        failedOrEmptyPath?.let { path ->
            runCatching {
                val f = File(path)
                if (f.exists() && f.delete()) {
                    Log.i(TAG, "[INFO] Removed incomplete MP4 file: $path")
                }
            }
        }
        Log.i(TAG, "[INFO] Local MP4 muxer closed")
    }
}
