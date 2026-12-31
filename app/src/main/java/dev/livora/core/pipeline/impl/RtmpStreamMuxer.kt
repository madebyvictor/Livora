package dev.livora.core.pipeline.impl

import android.media.MediaCodec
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

private const val TAG = "[LivoraRtmp]"

/**
 * RTMP implementation of [StreamMuxer] using pedroSG94's RootEncoder transport layer.
 *
 * Only uses the library's RTMP packetizer and socket transport — the entire capture and
 * encode pipeline is our own (MediaProjection -> OpenGL -> MediaCodec).
 *
 * Important API notes for RootEncoder 2.4.8:
 *   - [RtmpClient.connect] is VOID and async — result arrives via [ConnectChecker] callbacks.
 *   - [RtmpClient.sendVideo] expects a [ByteBuffer] + [MediaCodec.BufferInfo].
 *   - SPS/PPS must be provided via [RtmpClient.setVideoInfo] before the first frame.
 *   - [ConnectChecker.onAuthSuccess] takes NO arguments (parent BitrateChecker provides onNewBitrate).
 *
 * Connection events are forwarded to [onConnectionEvent] for the session state machine.
 */
class RtmpStreamMuxer(
    private val onConnectionEvent: (RtmpConnectionEvent) -> Unit
) : StreamMuxer {

    private var rtmpClient: RtmpClient? = null
    private val _isConnected = AtomicBoolean(false)

    override val isConnected: Boolean get() = _isConnected.get()

    private val checker = object : ConnectChecker {
        override fun onConnectionStarted(url: String) {
            Log.i(TAG, "[INFO] RTMP connecting to $url")
        }
        override fun onConnectionSuccess() {
            _isConnected.set(true)
            Log.i(TAG, "[INFO] RTMP connected")
            onConnectionEvent(RtmpConnectionEvent.Connected)
        }
        override fun onConnectionFailed(reason: String) {
            _isConnected.set(false)
            Log.w(TAG, "[WARN] RTMP connection failed: $reason")
            onConnectionEvent(RtmpConnectionEvent.Failed(reason))
        }
        override fun onNewBitrate(bitrate: Long) {
            Log.i(TAG, "[INFO] RTMP measured bitrate: ${bitrate / 1000}kbps")
            onConnectionEvent(RtmpConnectionEvent.BitrateUpdate(bitrate))
        }
        override fun onDisconnect() {
            _isConnected.set(false)
            Log.w(TAG, "[WARN] RTMP disconnected")
            onConnectionEvent(RtmpConnectionEvent.Disconnected)
        }
        override fun onAuthError() {
            _isConnected.set(false)
            Log.e(TAG, "[FAIL] RTMP auth error — stream key rejected")
            onConnectionEvent(RtmpConnectionEvent.AuthRejected)
        }
        override fun onAuthSuccess() {
            Log.i(TAG, "[INFO] RTMP auth success")
        }
    }

    override suspend fun connect(destination: StreamDestination): Unit = withContext(Dispatchers.IO) {
        val endpoint = destination as? StreamDestination.RtmpEndpoint
            ?: throw MuxerConnectionException("RtmpStreamMuxer requires an RtmpEndpoint destination")

        val client = RtmpClient(checker)
        rtmpClient = client

        // Provide stream resolution metadata before connecting
        // These are set after encoder configure via setVideoInfo()
        val rtmpUrl = "${endpoint.url}/${endpoint.streamKey}"
        Log.i(TAG, "[INFO] RTMP connect() -> $rtmpUrl")
        client.connect(rtmpUrl)
        // Result arrives asynchronously via ConnectChecker.onConnectionSuccess / onConnectionFailed
    }

    /**
     * Must be called with the SPS and PPS NAL units from the encoder output format
     * before the first [writeVideo] call. Provides codec parameters to the RTMP ingest.
     */
    fun setVideoInfo(sps: ByteBuffer, pps: ByteBuffer) {
        // RtmpClient.setVideoInfo takes sps, pps, and an optional vps (for HEVC; null for H.264)
        rtmpClient?.setVideoInfo(sps, pps, ByteBuffer.allocate(0))
        Log.i(TAG, "[INFO] RTMP video info set (SPS/PPS delivered)")
    }

    fun setVideoResolution(width: Int, height: Int, fps: Int) {
        rtmpClient?.setVideoResolution(width, height)
        rtmpClient?.setFps(fps)
    }

    override suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    ): Unit = withContext(Dispatchers.IO) {
        val client = rtmpClient ?: return@withContext
        if (!_isConnected.get()) return@withContext
        try {
            val buf = ByteBuffer.wrap(data)
            val info = MediaCodec.BufferInfo().apply {
                offset = 0
                size = data.size
                this.presentationTimeUs = presentationTimeUs
                flags = if (isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            }
            client.sendVideo(buf, info)
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] RTMP video write error: ${e.message}")
            throw MuxerWriteException("RTMP video write failed", e)
        }
    }

    override suspend fun writeAudio(data: ByteArray, presentationTimeUs: Long): Unit =
        withContext(Dispatchers.IO) {
            val client = rtmpClient ?: return@withContext
            if (!_isConnected.get()) return@withContext
            runCatching {
                val buf = ByteBuffer.wrap(data)
                val info = MediaCodec.BufferInfo().apply {
                    offset = 0
                    size = data.size
                    this.presentationTimeUs = presentationTimeUs
                }
                client.sendAudio(buf, info)
            }
            Unit
        }

    override suspend fun disconnect(): Unit = withContext(Dispatchers.IO) {
        _isConnected.set(false)
        rtmpClient?.disconnect()
        rtmpClient = null
        Log.i(TAG, "[INFO] RTMP disconnected cleanly")
    }
}

sealed class RtmpConnectionEvent {
    data object Connected : RtmpConnectionEvent()
    data class Failed(val reason: String) : RtmpConnectionEvent()
    data object Disconnected : RtmpConnectionEvent()
    data object AuthRejected : RtmpConnectionEvent()
    data class BitrateUpdate(val bitrateBps: Long) : RtmpConnectionEvent()
}
