package dev.livora.core.pipeline.impl

import android.util.Log
import com.pedro.rtmp.rtmp.RtmpClient
import com.pedro.rtmp.utils.ConnectChecker
import dev.livora.core.pipeline.MuxerConnectionException
import dev.livora.core.pipeline.MuxerWriteException
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.pipeline.StreamMuxer
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "[LivoraRtmp]"

/**
 * RTMP implementation of [StreamMuxer] using pedroSG94's RootEncoder transport layer.
 *
 * Only uses the library's RTMP packetizer/transport — the entire capture and encode
 * pipeline is our own (MediaProjection → OpenGL → MediaCodec). The library handles:
 *   - RTMP handshake
 *   - AMF metadata encoding
 *   - FLV tag muxing
 *   - TCP socket management
 *
 * Connection events are forwarded to [onConnectionEvent] for the state machine.
 */
class RtmpStreamMuxer(
    private val onConnectionEvent: (RtmpConnectionEvent) -> Unit
) : StreamMuxer {

    private var rtmpClient: RtmpClient? = null
    private val _isConnected = AtomicBoolean(false)

    override val isConnected: Boolean get() = _isConnected.get()

    override suspend fun connect(destination: StreamDestination) = withContext(Dispatchers.IO) {
        val endpoint = destination as? StreamDestination.RtmpEndpoint
            ?: throw MuxerConnectionException("RtmpStreamMuxer requires an RtmpEndpoint destination")

        val checker = object : ConnectChecker {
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
                Log.e(TAG, "[FAIL] RTMP auth error")
                onConnectionEvent(RtmpConnectionEvent.AuthRejected)
            }
            override fun onAuthSuccess(url: String) {
                Log.i(TAG, "[INFO] RTMP auth success")
            }
        }

        rtmpClient = RtmpClient(checker).also { client ->
            val rtmpUrl = "${endpoint.url}/${endpoint.streamKey}"
            val connected = client.connect(rtmpUrl)
            if (!connected) {
                throw MuxerConnectionException("RTMP connect() returned false for $rtmpUrl")
            }
        }
    }

    override suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    ) = withContext(Dispatchers.IO) {
        val client = rtmpClient ?: return@withContext
        if (!_isConnected.get()) return@withContext
        try {
            client.sendVideo(data, isKeyFrame, presentationTimeUs)
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] RTMP video write error: ${e.message}")
            throw MuxerWriteException("RTMP video write failed", e)
        }
    }

    override suspend fun writeAudio(data: ByteArray, presentationTimeUs: Long) =
        withContext(Dispatchers.IO) {
            val client = rtmpClient ?: return@withContext
            if (!_isConnected.get()) return@withContext
            runCatching { client.sendAudio(data, presentationTimeUs) }
        }

    override suspend fun disconnect() = withContext(Dispatchers.IO) {
        rtmpClient?.disconnect()
        rtmpClient = null
        _isConnected.set(false)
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
