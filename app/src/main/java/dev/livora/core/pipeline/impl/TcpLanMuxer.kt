package dev.livora.core.pipeline.impl

import android.os.Build
import android.util.Log
import dev.livora.BuildConfig
import dev.livora.core.pipeline.AudioTrackCodec
import dev.livora.core.pipeline.AudioTrackId
import dev.livora.core.pipeline.MuxerConnectionException
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.pipeline.StreamMuxer
import dev.livora.core.session.CameraCapabilitiesInfo
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.nio.charset.StandardCharsets
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

private const val TAG = "[LivoraTcpLan]"
private val MAGIC = byteArrayOf('L'.code.toByte(), 'V'.code.toByte(), 'R'.code.toByte(), '1'.code.toByte())
private const val PROTOCOL_VERSION: Byte = 1
private const val HEADER_LEN = 20
private const val MAX_PAYLOAD_LEN = 16 * 1024 * 1024

private const val PKT_SESSION_HELLO: Byte = 0x01
private const val PKT_SESSION_ACK: Byte = 0x02
private const val PKT_VIDEO_CONFIG: Byte = 0x03
private const val PKT_VIDEO_FRAME: Byte = 0x04
private const val PKT_PING: Byte = 0x07
private const val PKT_PONG: Byte = 0x08
private const val PKT_CONTROL: Byte = 0x09
private const val PKT_EOS: Byte = 0x0A

private const val VIDEO_FLAG_KEYFRAME = 0x0001
private const val SEND_BUFFER_BYTES = 1024 * 1024
private const val CONNECT_TIMEOUT_MS = 5000

data class LanHelloParams(
    val transportMode: String,
    val captureMode: String = "screen",
    val videoMime: String,
    val width: Int,
    val height: Int,
    val fps: Int,
    val gameAudioEnabled: Boolean,
    val gameSampleRate: Int,
    val gameChannels: Int,
    val micAudioEnabled: Boolean,
    val micSampleRate: Int,
    val micChannels: Int,
    val cameraCapabilities: CameraCapabilitiesInfo? = null,
    val colorStandard: String = "bt709",
    val colorRange: String = "limited"
)

interface TcpLanControlListener {
    fun onConnected()
    fun onDisconnected(reason: String)
    fun onRequestKeyFrame()
    fun onSetBitrate(bps: Int)
    fun onSetCameraFacing(facing: String) {}
    fun onSetCameraZoom(zoomRatio: Float) {}
    fun onSetExposureComp(evSteps: Int) {}
    fun onSetTorch(enabled: Boolean) {}
    fun onTriggerAutofocus() {}
    fun onSetCaptureMode(mode: String) {}
}

/**
 * Livora 2.0 low-latency framed TCP muxer (`LVR1` wire protocol).
 *
 * Connects directly to the Windows `livora-pc` receiver over USB (`adb reverse` -> 127.0.0.1)
 * or Wi-Fi 5/6 LAN. Sends video and unmixed Game/Mic audio tracks with zero re-encoding.
 *
 * Uses a bounded TX channel with keyframe-aware drop policy so backpressure never stalls
 * MediaCodec or accumulates multi-second latency.
 */
class TcpLanMuxer(
    @Volatile private var helloParams: LanHelloParams,
    private val controlListener: TcpLanControlListener? = null
) : StreamMuxer {

    private data class OutPacket(
        val type: Byte,
        val flags: Int,
        val ptsUs: Long,
        val payload: ByteArray,
        val isVideoNonKey: Boolean = false
    )

    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private val socketLock = Any()
    private val connectedFlag = AtomicBoolean(false)
    private val bytesSent = AtomicLong(0L)
    private val droppedCount = AtomicLong(0L)
    private val waitingForKeyFrame = AtomicBoolean(false)

    @Volatile private var socket: Socket? = null
    @Volatile private var outStream: DataOutputStream? = null
    @Volatile private var inStream: DataInputStream? = null
    @Volatile private var txChannel: Channel<OutPacket>? = null
    private var writerJob: Job? = null
    private var readerJob: Job? = null
    private var statsJob: Job? = null
    @Volatile private var cachedVideoConfig: ByteArray? = null

    private val _measuredBitrateBps = MutableStateFlow(0L)
    val measuredBitrateBps: StateFlow<Long> = _measuredBitrateBps.asStateFlow()

    private val _rttMs = MutableStateFlow(0L)
    val rttMs: StateFlow<Long> = _rttMs.asStateFlow()

    override val isConnected: Boolean
        get() = connectedFlag.get()

    override suspend fun connect(destination: StreamDestination): Unit = withContext(Dispatchers.IO) {
        val target = destination as? StreamDestination.TcpLanEndpoint
            ?: throw MuxerConnectionException("TcpLanMuxer requires StreamDestination.TcpLanEndpoint")

        if (connectedFlag.get()) {
            disconnect()
        }

        try {
            val s = Socket()
            s.tcpNoDelay = true
            s.sendBufferSize = SEND_BUFFER_BYTES
            s.connect(InetSocketAddress(target.host, target.port), CONNECT_TIMEOUT_MS)

            val output = DataOutputStream(BufferedOutputStream(s.getOutputStream(), 64 * 1024))
            val input = DataInputStream(BufferedInputStream(s.getInputStream(), 16 * 1024))

            synchronized(socketLock) {
                socket = s
                outStream = output
                inStream = input
                bytesSent.set(0L)
                droppedCount.set(0L)
                waitingForKeyFrame.set(false)

                val channel = Channel<OutPacket>(capacity = 128)
                txChannel = channel
                connectedFlag.set(true)

                writerJob = scope.launch { runWriterLoop(channel, output) }
                readerJob = scope.launch { runReaderLoop(input) }
                statsJob = scope.launch { runStatsLoop() }
            }

            sendHello()
            Log.i(TAG, "[INFO] Connected to LVR1 receiver at ${target.host}:${target.port} (usb=${target.isUsbTunnel})")
            controlListener?.onConnected()
        } catch (e: Exception) {
            cleanupSocket()
            throw MuxerConnectionException("Failed to connect to ${target.host}:${target.port}: ${e.message}", e)
        }
    }

    /**
     * Notify the Windows receiver of a live stream resize/rotation (e.g., portrait <-> landscape)
     * over the existing TCP connection so it restarts the decoder cleanly with zero disconnect.
     */
    fun sendSessionHelloUpdate(width: Int, height: Int, colorStandard: String? = null, colorRange: String? = null) {
        helloParams = helloParams.copy(
            width = width,
            height = height,
            colorStandard = colorStandard ?: helloParams.colorStandard,
            colorRange = colorRange ?: helloParams.colorRange
        )
        if (connectedFlag.get()) {
            sendHello()
        }
    }

    override suspend fun writeVideoConfig(data: ByteArray, presentationTimeUs: Long) {
        cachedVideoConfig = data.copyOf()
        enqueueReliable(OutPacket(PKT_VIDEO_CONFIG, 0, presentationTimeUs, data))
    }

    override suspend fun writeVideo(data: ByteArray, presentationTimeUs: Long, isKeyFrame: Boolean) {
        if (!connectedFlag.get()) return
        if (waitingForKeyFrame.get()) {
            if (!isKeyFrame) {
                droppedCount.incrementAndGet()
                return
            }
            waitingForKeyFrame.set(false)
            cachedVideoConfig?.let { cfg ->
                enqueue(OutPacket(PKT_VIDEO_CONFIG, 0, presentationTimeUs, cfg))
            }
        }
        val flags = if (isKeyFrame) VIDEO_FLAG_KEYFRAME else 0
        enqueue(
            OutPacket(
                type = PKT_VIDEO_FRAME,
                flags = flags,
                ptsUs = presentationTimeUs,
                payload = data,
                isVideoNonKey = !isKeyFrame
            )
        )
    }

    override suspend fun writeAudioTrack(
        trackId: AudioTrackId,
        data: ByteArray,
        presentationTimeUs: Long,
        codec: AudioTrackCodec
    ) {
        if (!connectedFlag.get() || data.isEmpty()) return
        enqueue(
            OutPacket(
                type = trackId.wirePacketType,
                flags = codec.wireFlag,
                ptsUs = presentationTimeUs,
                payload = data
            )
        )
    }

    override suspend fun disconnect(): Unit = withContext(Dispatchers.IO) {
        if (connectedFlag.compareAndSet(true, false)) {
            runCatching {
                txChannel?.trySend(OutPacket(PKT_EOS, 0, 0L, ByteArray(0)))
            }
            cleanupSocket()
            Log.i(TAG, "[INFO] Disconnected from LVR1 receiver")
        }
    }

    /** Release coroutine scope permanently after the session ends. */
    fun release() {
        connectedFlag.set(false)
        cleanupSocket()
        scope.cancel()
    }

    private fun enqueueReliable(packet: OutPacket) {
        val ch = txChannel ?: return
        if (!ch.trySend(packet).isSuccess) {
            scope.launch {
                runCatching { ch.send(packet) }
            }
        }
    }

    private fun enqueue(packet: OutPacket) {
        val ch = txChannel ?: return
        val sent = ch.trySend(packet)
        if (!sent.isSuccess) {
            droppedCount.incrementAndGet()
            if (packet.isVideoNonKey || packet.type == PKT_VIDEO_FRAME) {
                if (waitingForKeyFrame.compareAndSet(false, true)) {
                    controlListener?.onRequestKeyFrame()
                }
            }
        }
    }

    private fun sendHello() {
        val json = JSONObject().apply {
            put("device_model", "${Build.MANUFACTURER} ${Build.MODEL}".trim())
            put("android_sdk", Build.VERSION.SDK_INT)
            put("app_version", BuildConfig.VERSION_NAME)
            put("transport_mode", helloParams.transportMode)
            put("capture_mode", helloParams.captureMode)
            put("video_mime", helloParams.videoMime)
            put("width", helloParams.width)
            put("height", helloParams.height)
            put("fps", helloParams.fps)
            put(
                "game_audio",
                JSONObject().apply {
                    put("enabled", helloParams.gameAudioEnabled)
                    put("codec", AudioTrackCodec.PCM_S16LE.wireName)
                    put("sample_rate", helloParams.gameSampleRate)
                    put("channels", helloParams.gameChannels)
                }
            )
            put(
                "mic_audio",
                JSONObject().apply {
                    put("enabled", helloParams.micAudioEnabled)
                    put("codec", AudioTrackCodec.PCM_S16LE.wireName)
                    put("sample_rate", helloParams.micSampleRate)
                    put("channels", helloParams.micChannels)
                }
            )
            put("color_standard", helloParams.colorStandard)
            put("color_range", helloParams.colorRange)
            helloParams.cameraCapabilities?.let { cam ->
                put(
                    "camera_capabilities",
                    JSONObject().apply {
                        put("has_front", cam.hasFront)
                        put("has_back", cam.hasBack)
                        put("active_facing", cam.activeFacing)
                        put("min_zoom", cam.minZoom.toDouble())
                        put("max_zoom", cam.maxZoom.toDouble())
                        put("ev_min", cam.evMin)
                        put("ev_max", cam.evMax)
                        put("has_torch", cam.hasTorch)
                    }
                )
            }
        }
        val bytes = json.toString().toByteArray(StandardCharsets.UTF_8)
        enqueueReliable(OutPacket(PKT_SESSION_HELLO, 0, 0L, bytes))
    }

    private suspend fun runWriterLoop(channel: Channel<OutPacket>, out: DataOutputStream) {
        val header = ByteBuffer.allocate(HEADER_LEN)
        try {
            for (pkt in channel) {
                if (!connectedFlag.get() && pkt.type != PKT_EOS) break
                if (pkt.payload.size > MAX_PAYLOAD_LEN) continue
                header.clear()
                header.put(MAGIC)
                header.put(PROTOCOL_VERSION)
                header.put(pkt.type)
                header.putShort(pkt.flags.toShort())
                header.putLong(pkt.ptsUs)
                header.putInt(pkt.payload.size)
                out.write(header.array(), 0, HEADER_LEN)
                if (pkt.payload.isNotEmpty()) {
                    out.write(pkt.payload)
                }
                // Batch-flush: only flush immediately when queue is drained or for control/hello/EOS.
                if (channel.isEmpty || pkt.type == PKT_SESSION_HELLO || pkt.type == PKT_VIDEO_CONFIG || pkt.type == PKT_EOS || pkt.type == PKT_PONG) {
                    out.flush()
                }
                bytesSent.addAndGet((HEADER_LEN + pkt.payload.size).toLong())
                if (pkt.type == PKT_EOS) break
            }
        } catch (e: Exception) {
            if (connectedFlag.getAndSet(false)) {
                Log.w(TAG, "[WARN] LVR1 writer error: ${e.message}")
                controlListener?.onDisconnected("write error: ${e.message}")
                cleanupSocket()
            }
        }
    }

    private suspend fun runReaderLoop(input: DataInputStream) {
        val headerBuf = ByteArray(HEADER_LEN)
        try {
            while (connectedFlag.get()) {
                input.readFully(headerBuf)
                val bb = ByteBuffer.wrap(headerBuf)
                val m0 = bb.get()
                val m1 = bb.get()
                val m2 = bb.get()
                val m3 = bb.get()
                if (m0 != MAGIC[0] || m1 != MAGIC[1] || m2 != MAGIC[2] || m3 != MAGIC[3]) {
                    throw IllegalStateException("Invalid LVR1 magic from server")
                }
                val version = bb.get()
                if (version != PROTOCOL_VERSION) {
                    throw IllegalStateException("Unsupported LVR1 version: $version")
                }
                val type = bb.get()
                bb.short // flags
                bb.long // ptsUs
                val payloadLen = bb.int
                if (payloadLen < 0 || payloadLen > MAX_PAYLOAD_LEN) {
                    throw IllegalStateException("Invalid payload length: $payloadLen")
                }
                val payload = ByteArray(payloadLen)
                if (payloadLen > 0) {
                    input.readFully(payload)
                }

                when (type) {
                    PKT_PING -> {
                        // Echo exact 8-byte timestamp back as PONG reliably so PC measures real RTT.
                        enqueueReliable(OutPacket(PKT_PONG, 0, 0L, payload))
                    }
                    PKT_PONG -> {
                        if (payload.size == 8) {
                            val sentUs = ByteBuffer.wrap(payload).long
                            val nowUs = System.nanoTime() / 1000L
                            _rttMs.value = ((nowUs - sentUs).coerceAtLeast(0L)) / 1000L
                        }
                    }
                    PKT_SESSION_ACK -> {
                        Log.i(TAG, "[INFO] SESSION_ACK: ${String(payload, StandardCharsets.UTF_8)}")
                    }
                    PKT_CONTROL -> {
                        handleControl(String(payload, StandardCharsets.UTF_8))
                    }
                }
            }
        } catch (e: Exception) {
            if (connectedFlag.getAndSet(false)) {
                Log.w(TAG, "[WARN] LVR1 reader error: ${e.message}")
                controlListener?.onDisconnected("connection lost: ${e.message}")
                cleanupSocket()
            }
        }
    }

    private fun handleControl(jsonText: String) {
        runCatching {
            val obj = JSONObject(jsonText)
            when (obj.optString("cmd")) {
                "request_keyframe" -> controlListener?.onRequestKeyFrame()
                "set_bitrate" -> {
                    val bps = obj.optInt("bps", 0)
                    if (bps > 0) controlListener?.onSetBitrate(bps)
                }
                "set_camera_facing" -> {
                    val facing = obj.optString("facing", "front")
                    controlListener?.onSetCameraFacing(facing)
                }
                "set_camera_zoom" -> {
                    val z = obj.optDouble("zoom_ratio", 1.0).toFloat()
                    controlListener?.onSetCameraZoom(z)
                }
                "set_exposure_comp" -> {
                    val ev = obj.optInt("ev_steps", 0)
                    controlListener?.onSetExposureComp(ev)
                }
                "set_torch" -> {
                    controlListener?.onSetTorch(obj.optBoolean("enabled", false))
                }
                "trigger_autofocus" -> controlListener?.onTriggerAutofocus()
                "set_capture_mode" -> {
                    controlListener?.onSetCaptureMode(obj.optString("mode", "screen"))
                }
            }
        }.onFailure {
            Log.w(TAG, "[WARN] Invalid CONTROL JSON: ${it.message}")
        }
    }

    private suspend fun runStatsLoop() {
        var lastBytes = 0L
        var lastTimeNs = System.nanoTime()
        var pingTick = 0
        val pingBuf = ByteBuffer.allocate(8)
        while (connectedFlag.get() && scope.isActive) {
            kotlinx.coroutines.delay(500L)
            val nowNs = System.nanoTime()
            val dtSec = ((nowNs - lastTimeNs).coerceAtLeast(1_000_000L)) / 1_000_000_000.0
            val curBytes = bytesSent.get()
            val delta = (curBytes - lastBytes).coerceAtLeast(0L)
            lastBytes = curBytes
            lastTimeNs = nowNs
            _measuredBitrateBps.value = ((delta * 8.0) / dtSec).toLong()
            if (++pingTick % 2 == 0) {
                pingBuf.clear()
                pingBuf.putLong(nowNs / 1000L)
                enqueue(OutPacket(PKT_PING, 0, 0L, pingBuf.array().copyOf()))
            }
        }
    }

    private fun cleanupSocket() {
        synchronized(socketLock) {
            txChannel?.close()
            txChannel = null
            statsJob?.cancel()
            statsJob = null
            writerJob?.cancel()
            writerJob = null
            readerJob?.cancel()
            readerJob = null
            runCatching { outStream?.close() }
            runCatching { inStream?.close() }
            runCatching { socket?.close() }
            outStream = null
            inStream = null
            socket = null
            _measuredBitrateBps.value = 0L
        }
    }
}
