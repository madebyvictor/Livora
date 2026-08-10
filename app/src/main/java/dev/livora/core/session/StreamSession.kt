package dev.livora.core.session

import android.content.Context
import android.media.projection.MediaProjection
import android.util.Log
import dev.livora.core.network.ConnectivityMonitor
import dev.livora.core.network.NetworkEventListener
import dev.livora.core.network.NetworkType
import dev.livora.core.pipeline.AudioCapture
import dev.livora.core.pipeline.AudioOutputListener
import dev.livora.core.pipeline.EncoderConfig
import dev.livora.core.pipeline.EncoderOutputListener
import dev.livora.core.pipeline.ReplayBuffer
import dev.livora.core.pipeline.impl.LocalMp4Muxer
import dev.livora.core.pipeline.impl.MediaCodecVideoEncoder
import dev.livora.core.pipeline.impl.OpenGLCompositorImpl
import dev.livora.core.pipeline.impl.RtmpConnectionEvent
import dev.livora.core.pipeline.impl.RtmpStreamMuxer
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.reliability.EndCause
import dev.livora.core.reliability.StreamSessionStateMachine
import dev.livora.core.reliability.StreamState
import dev.livora.core.thermal.DegradationListener
import dev.livora.core.thermal.DegradationStep
import dev.livora.core.thermal.ThermalGovernor
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

private const val TAG = "[LivoraSession]"

/**
 * Orchestrates the full streaming pipeline for one session.
 *
 * Wires together:
 *   Screen capture -> GPU compositor -> MediaCodec encoder
 *       -> RTMP muxer (live stream) + Local MP4 muxer (recording, optional)
 *
 * Also wires:
 *   - [StreamSessionStateMachine] for lifecycle state
 *   - [ThermalGovernor] for degradation enforcement
 *   - [ConnectivityMonitor] for event-driven reconnect
 *   - [ReplayBuffer] for buffering during reconnect windows
 *
 * One [StreamSession] instance = one live stream session.
 * Create a new instance for each new stream.
 */
class StreamSession(
    private val context: Context,
    private val config: StreamSessionConfig,
    private val rtmpDestination: StreamDestination.RtmpEndpoint
) : DegradationListener, NetworkEventListener {

    private val scope = CoroutineScope(Dispatchers.Default + SupervisorJob())

    // Pipeline components
    private val compositor = OpenGLCompositorImpl()
    private val encoder = MediaCodecVideoEncoder()
    private val rtmpMuxer = RtmpStreamMuxer(::onRtmpEvent)
    private val mp4Muxer: LocalMp4Muxer? =
        if (config.enableLocalRecording) LocalMp4Muxer() else null

    private val audioCapture = AudioCapture(object : AudioOutputListener {
        override fun onAudioFrame(pcmData: ByteArray) {
            // Phase 3: AAC encode + write to muxers
        }
        override fun onAudioError(cause: Throwable) {
            Log.w(TAG, "[WARN] Audio capture error: ${cause.message}")
        }
    })

    private val replayBuffer = ReplayBuffer()
    private val screenCaptureManager = ScreenCaptureManager(context)
    private val connectivityMonitor = ConnectivityMonitor(context)

    private val powerManager =
        context.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager
    private val thermalGovernor = ThermalGovernor(powerManager, this)

    val stateMachine = StreamSessionStateMachine(
        onStateChange = { state -> onStateChanged(state) }
    )
    val state: StateFlow<StreamState> = stateMachine.state

    // Tracks current configured bitrate so thermal degradation can scale it
    private var currentBitrateBps = config.bitrateBps

    // -------------------------------------------------------------------------
    // Session start
    // -------------------------------------------------------------------------

    /**
     * Start the session. Initializes the pipeline and begins the RTMP handshake.
     *
     * @param projection Granted [MediaProjection] from the permission result.
     */
    fun start(projection: MediaProjection) {
        Log.i(TAG, "[INFO] Stream session starting")

        // 1. Configure encoder (uses profile-validated codec and size)
        encoder.configure(
            EncoderConfig(
                codecMime = config.codecMime,
                encoderName = config.encoderName,
                width = config.width,
                height = config.height,
                fps = config.fps,
                bitrateBps = config.bitrateBps
            )
        )

        // 2. Initialize compositor, bind to encoder input surface
        compositor.initialize(encoder.inputSurface())
        compositor.setOutputSize(config.width, config.height)

        // 3. Start screen capture → compositor
        screenCaptureManager.start(
            projection = projection,
            outputSurface = compositor.screenInputSurface(),
            width = config.width,
            height = config.height
        )

        // 4. Wire encoder output to muxers + replay buffer
        encoder.setOutputListener(object : EncoderOutputListener {
            override fun onEncodedFrame(data: ByteArray, presentationTimeUs: Long, isKeyFrame: Boolean) {
                val frame = ReplayBuffer.EncodedFrame(data, presentationTimeUs, isKeyFrame)

                when (val s = stateMachine.state.value) {
                    is StreamState.Live, is StreamState.Degraded -> {
                        // Deliver to RTMP live
                        scope.launch {
                            runCatching {
                                rtmpMuxer.writeVideo(data, presentationTimeUs, isKeyFrame)
                            }.onFailure { e ->
                                Log.w(TAG, "[WARN] RTMP write failed: ${e.message}")
                                stateMachine.onNetworkLost()
                            }
                        }
                        // Always push to replay buffer (dual output)
                        replayBuffer.push(frame)
                        // Local recording
                        if (mp4Muxer != null) {
                            scope.launch {
                                runCatching { mp4Muxer.writeVideo(data, presentationTimeUs, isKeyFrame) }
                            }
                        }
                    }
                    is StreamState.Reconnecting -> {
                        // Buffer frames while reconnecting
                        replayBuffer.push(frame)
                    }
                    else -> { /* Idle/Ended: discard */ }
                }
            }

            override fun onEndOfStream() {
                Log.i(TAG, "[INFO] Encoder end of stream")
            }

            override fun onEncoderError(cause: Throwable) {
                Log.e(TAG, "[FAIL] Fatal encoder error: ${cause.message}")
                stateMachine.onEncoderFatal()
                teardown()
            }
        })

        // 5. Start encoder
        encoder.start()

        // 6. Start audio capture
        audioCapture.start()

        // 7. Connect RTMP
        stateMachine.startConnecting()
        connectToRtmp()

        // 8. Start thermal governance
        thermalGovernor.start()

        // 9. Start connectivity monitoring
        connectivityMonitor.start(this)
    }

    // -------------------------------------------------------------------------
    // RTMP connection
    // -------------------------------------------------------------------------

    private fun connectToRtmp() {
        scope.launch {
            try {
                rtmpMuxer.connect(rtmpDestination)
            } catch (e: Exception) {
                Log.e(TAG, "[FAIL] RTMP initial connect failed: ${e.message}")
                stateMachine.onConnectionTimeout()
            }
        }
    }

    private fun reconnectRtmp() {
        scope.launch {
            try {
                rtmpMuxer.disconnect()
                rtmpMuxer.connect(rtmpDestination)
                // On success, flush buffer
                val buffered = replayBuffer.drainForFlush()
                for (frame in buffered) {
                    rtmpMuxer.writeVideo(frame.data, frame.presentationTimeUs, frame.isKeyFrame)
                }
                stateMachine.onResumed()
            } catch (e: Exception) {
                Log.w(TAG, "[WARN] Reconnect attempt failed: ${e.message}")
                // State machine will schedule next attempt via backoff
            }
        }
    }

    private fun onRtmpEvent(event: RtmpConnectionEvent) {
        when (event) {
            is RtmpConnectionEvent.Connected -> stateMachine.onConnected()
            is RtmpConnectionEvent.Disconnected -> stateMachine.onNetworkLost()
            is RtmpConnectionEvent.Failed -> stateMachine.onNetworkLost()
            is RtmpConnectionEvent.AuthRejected -> stateMachine.endWithApplicationRejection(EndCause.AUTH_REJECTED)
            is RtmpConnectionEvent.BitrateUpdate -> {
                // RTMP is reporting measured downstream bitrate — could update UI
                Log.i(TAG, "[INFO] RTMP measured bitrate: ${event.bitrateBps / 1000}kbps")
            }
        }
    }

    // -------------------------------------------------------------------------
    // State machine callbacks
    // -------------------------------------------------------------------------

    private fun onStateChanged(state: StreamState) {
        Log.i(TAG, "[INFO] Session state -> ${state::class.simpleName}")
        when (state) {
            is StreamState.Reconnecting -> {
                // The state machine has scheduled a reconnect — attempt it
                scope.launch {
                    kotlinx.coroutines.delay(state.nextAttemptInMs)
                    reconnectRtmp()
                }
            }
            is StreamState.Ended -> {
                teardown()
            }
            else -> {}
        }
    }

    // -------------------------------------------------------------------------
    // User-initiated stop
    // -------------------------------------------------------------------------

    fun stop() {
        stateMachine.stopByUser()
    }

    // -------------------------------------------------------------------------
    // Thermal degradation
    // -------------------------------------------------------------------------

    override fun onDegradationStepChanged(step: DegradationStep, headroom: Float) {
        Log.w(TAG, "[WARN] Thermal degradation applied: $step")
        when (step) {
            DegradationStep.OVERLAYS_REDUCED -> {
                // Phase 3: disable animated overlay effects in compositor
            }
            DegradationStep.BITRATE_REDUCED -> {
                val reduced = (currentBitrateBps * ThermalGovernor.BITRATE_REDUCTION_FACTOR).roundToInt()
                encoder.requestBitrateChange(reduced)
                stateMachine.onDegraded("bitrate reduced to ${reduced / 1000}kbps")
            }
            DegradationStep.FPS_CAPPED_30 -> {
                // Phase 3: signal compositor to drop frame rate
                // MediaCodec does not support dynamic fps change — need to throttle render loop
                stateMachine.onDegraded("fps capped at 30")
            }
            DegradationStep.USER_ACTION_REQUIRED -> {
                stateMachine.onDegraded("thermal critical — user action required")
                // UI layer observes state.value = Degraded and shows warning dialog
            }
            DegradationStep.NONE -> {}
        }
    }

    // -------------------------------------------------------------------------
    // Network events
    // -------------------------------------------------------------------------

    override fun onNetworkAvailable(type: NetworkType) {
        Log.i(TAG, "[INFO] Network restored: $type")
        stateMachine.onNetworkAvailable()
    }

    override fun onNetworkLost() {
        stateMachine.onNetworkLost()
    }

    override fun onNetworkDegraded() {
        stateMachine.onDegraded("network degraded")
    }

    // -------------------------------------------------------------------------
    // Teardown
    // -------------------------------------------------------------------------

    private fun teardown() {
        Log.i(TAG, "[INFO] Session teardown")
        thermalGovernor.stop()
        connectivityMonitor.stop()
        audioCapture.stop()
        encoder.signalEndOfInput()
        screenCaptureManager.stop()
        scope.launch {
            runCatching { rtmpMuxer.disconnect() }
            runCatching { mp4Muxer?.disconnect() }
            replayBuffer.clear()
            compositor.release()
            encoder.release()
        }
    }
}
