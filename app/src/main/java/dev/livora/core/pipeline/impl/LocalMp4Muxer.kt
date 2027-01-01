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
    private var videoTrack = -1
    private var audioTrack = -1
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

        muxer = MediaMuxer(file.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        _isConnected.set(true)
        Log.i(TAG, "[INFO] Local MP4 muxer opened: ${file.absolutePath}")
    }

    override suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    ) = withContext(Dispatchers.IO) {
        val m = muxer ?: return@withContext
        if (!_isConnected.get()) return@withContext

        // The first data we receive may be the codec config (SPS/PPS).
        // MediaMuxer requires we call addTrack() with the output format before start().
        // Since we use async MediaCodec, we get the format via onOutputFormatChanged.
        // The session wires the format here via setVideoFormat().
        if (!started) {
            Log.w(TAG, "[WARN] MP4 muxer received frame before start — dropping")
            return@withContext
        }

        try {
            val buf = java.nio.ByteBuffer.wrap(data)
            val info = MediaCodec.BufferInfo().apply {
                offset = 0
                size = data.size
                this.presentationTimeUs = presentationTimeUs
                flags = if (isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            }
            m.writeSampleData(videoTrack, buf, info)
        } catch (e: Exception) {
            throw MuxerWriteException("MP4 video write failed", e)
        }
    }

    override suspend fun writeAudio(data: ByteArray, presentationTimeUs: Long): Unit =
        withContext(Dispatchers.IO) {
            val m = muxer ?: return@withContext
            if (!started || audioTrack < 0) return@withContext
            runCatching {
                val buf = java.nio.ByteBuffer.wrap(data)
                val info = MediaCodec.BufferInfo().apply {
                    offset = 0
                    size = data.size
                    this.presentationTimeUs = presentationTimeUs
                }
                m.writeSampleData(audioTrack, buf, info)
            }
            Unit
        }

    /** Register encoder video output format; starts muxer once all expected tracks are ready. */
    fun setVideoFormat(format: MediaFormat) {
        synchronized(lock) {
            val m = muxer ?: return
            if (started || videoTrack >= 0) return
            videoTrack = m.addTrack(format)
            tryStartLocked(m)
        }
    }

    /** Register encoder audio output format; starts muxer once all expected tracks are ready. */
    fun setAudioFormat(format: MediaFormat) {
        synchronized(lock) {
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
        _isConnected.set(false)
        val m = muxer ?: return@withContext
        runCatching {
            if (started) m.stop()
            m.release()
        }
        muxer = null
        started = false
        videoTrack = -1
        audioTrack = -1
        Log.i(TAG, "[INFO] Local MP4 muxer closed")
    }
}
