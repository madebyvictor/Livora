package dev.livora.core.session

import android.content.Context
import android.hardware.display.DisplayManager
import android.media.projection.MediaProjection
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.util.DisplayMetrics
import android.util.Log
import android.view.Display
import android.view.Surface
import android.view.WindowManager
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import dev.livora.core.network.ConnectivityMonitor
import dev.livora.core.network.NetworkEventListener
import dev.livora.core.network.NetworkType
import dev.livora.core.pipeline.AudioMixer
import dev.livora.core.pipeline.AudioTrackCodec
import dev.livora.core.pipeline.AudioTrackId
import dev.livora.core.pipeline.ClipExporter
import dev.livora.core.pipeline.DualAudioTrackListener
import dev.livora.core.pipeline.EncoderConfig
import dev.livora.core.pipeline.EncoderOutputListener
import dev.livora.core.pipeline.GameAudioCapture
import dev.livora.core.pipeline.MicAudioCapture
import dev.livora.core.pipeline.ReplayBuffer
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.pipeline.impl.AudioEncoderOutputListener
import dev.livora.core.pipeline.impl.LanHelloParams
import dev.livora.core.pipeline.impl.LocalMp4Muxer
import dev.livora.core.pipeline.impl.MediaCodecAudioEncoder
import dev.livora.core.pipeline.impl.MediaCodecVideoEncoder
import dev.livora.core.pipeline.impl.OpenGLCompositorImpl
import dev.livora.core.pipeline.impl.RtmpConnectionEvent
import dev.livora.core.pipeline.impl.RtmpStreamMuxer
import dev.livora.core.pipeline.impl.TcpLanControlListener
import dev.livora.core.pipeline.impl.TcpLanMuxer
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
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

private const val TAG = "[LivoraSession]"

/**
 * Orchestrates the full streaming pipeline for one session.
 *
 * Livora 2.0 supports:
 *   - RTMP ingest (`StreamDestination.RtmpEndpoint`) via mixed AAC-LC + H.264
 *   - Windows PC receiver (`StreamDestination.TcpLanEndpoint`) via `LVR1` framed TCP
 *     with separate unmixed Game (Android 10+ AudioPlaybackCapture) and Mic PCM-16LE tracks
 *   - Optional parallel local MP4 recording and 0% CPU instant replay clips
 */
class StreamSession(
    private val context: Context,
    private val config: StreamSessionConfig,
    private val destination: StreamDestination
) : DegradationListener, NetworkEventListener {

    private val scope = CoroutineScope(Dispatchers.Default + SupervisorJob())
    // Single-threaded FIFO dispatcher guarantees strict SPS/PPS -> IDR -> P-frame & audio order.
    private val muxDispatcher = Dispatchers.IO.limitedParallelism(1)
    private val muxScope = CoroutineScope(muxDispatcher + SupervisorJob())

    private var compositor = OpenGLCompositorImpl()
    private var encoder = MediaCodecVideoEncoder()
    private val mp4Muxer: LocalMp4Muxer? =
        if (config.enableLocalRecording) {
            LocalMp4Muxer(expectAudio = config.enableGameAudio || config.enableMicAudio)
        } else {
            null
        }
    private val audioEncoder = MediaCodecAudioEncoder()
    private val audioMixer = AudioMixer()

    @Volatile private var lastCodecConfig: ByteArray? = null
    @Volatile private var currentWidth: Int = config.width
    @Volatile private var currentHeight: Int = config.height
    @Volatile private var micMuted: Boolean = false
    @Volatile private var gameMuted: Boolean = false
    @Volatile private var streamPaused: Boolean = false
    @Volatile private var micGainPercent: Int = 100
    @Volatile private var gameGainPercent: Int = 100
    @Volatile private var micCaptureActive: Boolean = false
    @Volatile private var lastMicPacketMs: Long = 0L
    private val audioRouteLock = Any()
    @Volatile private var micBypassed: Boolean = true
    @Volatile private var consecutiveFreshMicFrames: Int = 0
    @Volatile private var tornDown: Boolean = false
    @Volatile private var resizing: Boolean = false
    @Volatile private var hasExplicitContentSize: Boolean = false
    private val encoderGeneration = java.util.concurrent.atomic.AtomicInteger(0)
    private var contentResizePendingRunnable: Runnable? = null
    private var lastDisplayPortrait: Boolean = config.height >= config.width
    private val displayManager: DisplayManager? =
        context.applicationContext.getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager
    private var glFrameTick: Int = 0
    private var rotationPendingRunnable: Runnable? = null
    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) {}
        override fun onDisplayRemoved(displayId: Int) {}
        override fun onDisplayChanged(displayId: Int) {
            if (displayId != Display.DEFAULT_DISPLAY || tornDown || activeCaptureMode != CaptureMode.SCREEN || hasExplicitContentSize) return
            val portrait = isDisplayPortrait()
            if (portrait == lastDisplayPortrait) return
            // Debounce rotation animation jitter so we reconfigure once per real orientation flip.
            val h = glHandler ?: return
            rotationPendingRunnable?.let { h.removeCallbacks(it) }
            val r = Runnable {
                if (!tornDown && activeCaptureMode == CaptureMode.SCREEN) {
                    val nowPortrait = isDisplayPortrait()
                    if (nowPortrait != lastDisplayPortrait) {
                        lastDisplayPortrait = nowPortrait
                        handleOrientationChange(nowPortrait)
                    }
                }
            }
            rotationPendingRunnable = r
            h.postDelayed(r, 300L)
        }
    }

    private val isLanMode: Boolean = destination is StreamDestination.TcpLanEndpoint
    private val rtmpMuxer: RtmpStreamMuxer? =
        if (destination is StreamDestination.RtmpEndpoint) RtmpStreamMuxer(::onRtmpEvent) else null
    private var tcpLanMuxer: TcpLanMuxer? = null

    private val dualAudioListener = object : DualAudioTrackListener {
        override fun onTrackPcmFrame(
            trackId: AudioTrackId,
            pcmData: ByteArray,
            sampleRate: Int,
            channels: Int,
            ptsUs: Long
        ) {
            val activeState = stateMachine.state.value
            val canSend = activeState is StreamState.Live || activeState is StreamState.Degraded
            val payload = when {
                trackId == AudioTrackId.MIC && (micMuted || streamPaused) -> ByteArray(pcmData.size)
                trackId == AudioTrackId.GAME && (gameMuted || streamPaused) -> ByteArray(pcmData.size)
                trackId == AudioTrackId.MIC && micGainPercent != 100 -> scalePcm16(pcmData, micGainPercent)
                trackId == AudioTrackId.GAME && gameGainPercent != 100 -> scalePcm16(pcmData, gameGainPercent)
                else -> pcmData
            }

            if (isLanMode && canSend) {
                muxScope.launch {
                    runCatching {
                        tcpLanMuxer?.writeAudioTrack(trackId, payload, ptsUs, AudioTrackCodec.PCM_S16LE)
                    }
                }
            }

            // Also mix into AAC encoder for RTMP and/or local MP4 recording.
            if (!isLanMode || mp4Muxer != null) {
                synchronized(audioRouteLock) {
                    when (trackId) {
                        AudioTrackId.GAME -> {
                            // Only route Game through AudioMixer when Mic is actively delivering chunks;
                            // if Discord/VoIP/BT stalls MicAudioCapture (>150 ms gap), clear stale samples
                            // and encode Game directly so stream/recording audio never freezes or doubles up.
                            val micFresh = micCaptureActive &&
                                (android.os.SystemClock.elapsedRealtime() - lastMicPacketMs <= 150L)
                            if (!micFresh) {
                                if (!micBypassed) {
                                    micBypassed = true
                                    consecutiveFreshMicFrames = 0
                                    audioMixer.clear()
                                }
                                audioEncoder.encodePcm(payload)
                            } else if (!micBypassed) {
                                audioMixer.submitGameStereoPcm(payload)
                            } else {
                                audioEncoder.encodePcm(payload)
                            }
                        }
                        AudioTrackId.MIC -> {
                            lastMicPacketMs = android.os.SystemClock.elapsedRealtime()
                            if (micBypassed) {
                                consecutiveFreshMicFrames++
                                if (consecutiveFreshMicFrames >= 2) {
                                    micBypassed = false
                                    audioMixer.clear()
                                }
                            }
                            if (!micBypassed) {
                                val mixed = audioMixer.mixWithMic(payload, channels)
                                if (mixed.isNotEmpty()) {
                                    audioEncoder.encodePcm(mixed)
                                }
                            }
                        }
                    }
                }
            }
        }

        override fun onTrackError(trackId: AudioTrackId, cause: Throwable) {
            Log.w(TAG, "[WARN] Audio track $trackId error: ${cause.message}")
        }
    }

    private val _micSilenced = MutableStateFlow(false)
    val micSilenced: StateFlow<Boolean> = _micSilenced.asStateFlow()

    private val gameAudioCapture = GameAudioCapture(dualAudioListener)
    private val micAudioCapture = MicAudioCapture(
        context = context,
        listener = dualAudioListener,
        onSilencedChanged = { silenced ->
            _micSilenced.value = silenced
            if (silenced) {
                Log.w(TAG, "[WARN] Mic silenced by another app (e.g. Discord or in-game VC)")
            }
        },
        onCaptureStopped = {
            synchronized(audioRouteLock) {
                micCaptureActive = false
                lastMicPacketMs = 0L
                micBypassed = true
                consecutiveFreshMicFrames = 0
                audioMixer.clear()
            }
        }
    )

    private var reconnectAttemptJob: Job? = null
    @Volatile private var pendingRtmpReconnectFlush: Boolean = false

    private val replayBuffer = ReplayBuffer()
    private val screenCaptureManager = ScreenCaptureManager(context)
    private val cameraCaptureManager = CameraCaptureManager(context)
    private val connectivityMonitor = ConnectivityMonitor(context)
    private val clipExporter = ClipExporter(context)
    private var activeProjection: MediaProjection? = null
    private var activeCaptureMode: CaptureMode = config.captureMode

    private val powerManager =
        context.getSystemService(Context.POWER_SERVICE) as android.os.PowerManager
    private val thermalGovernor = ThermalGovernor(powerManager, this, config.thermalMode)

    // Dedicated thread-affine EGL/GLES render thread driving compositor.renderFrame()
    // at display priority with nanosecond deadline pacing for locked target FPS.
    private var glThread: HandlerThread? = null
    private var glHandler: Handler? = null
    @Volatile private var glRunning = false
    private val frameIntervalNs: Long = 1_000_000_000L / config.fps.coerceAtLeast(15)
    private var nextFrameDeadlineNs: Long = 0L
    private val glRenderRunnable = object : Runnable {
        override fun run() {
            if (!glRunning) return
            // Poll real physical display rotation every ~20 frames (~330ms).
            // Needed on Android 14/15 because OEMs may throttle DisplayListener for background apps during games.
            // Skipped once Android 14/15 single-app onCapturedContentResize drives sizing explicitly.
            // Keep a single fixed encoder canvas in RTMP mode; dynamic resize is for USB/LAN PC capture.
            if (isLanMode && activeCaptureMode == CaptureMode.SCREEN && !resizing && !hasExplicitContentSize && (++glFrameTick % 20 == 0)) {
                val nowPortrait = isDisplayPortrait()
                if (nowPortrait != lastDisplayPortrait) {
                    Log.i(TAG, "[INFO] Orientation change detected via poll: portrait=$nowPortrait")
                    lastDisplayPortrait = nowPortrait
                    handleOrientationChange(nowPortrait)
                    return
                }
            }
            runCatching { compositor.renderFrame() }
                .onFailure { e -> Log.w(TAG, "[WARN] GL render frame skipped: ${e.message}") }
            if (glRunning) {
                val nowNs = System.nanoTime()
                nextFrameDeadlineNs += frameIntervalNs
                if (nowNs - nextFrameDeadlineNs > frameIntervalNs * 2L) {
                    nextFrameDeadlineNs = nowNs + frameIntervalNs
                }
                val remainingNs = nextFrameDeadlineNs - nowNs
                if (remainingNs <= 500_000L) {
                    glHandler?.post(this)
                } else {
                    glHandler?.postDelayed(this, (remainingNs + 500_000L) / 1_000_000L)
                }
            }
        }
    }

    val stateMachine = StreamSessionStateMachine(
        onStateChange = { state -> onStateChanged(state) }
    )
    val state: StateFlow<StreamState> = stateMachine.state

    private val _measuredBitrateBps = MutableStateFlow(0L)
    val measuredBitrateBps: StateFlow<Long> = _measuredBitrateBps.asStateFlow()

    private val _rttMs = MutableStateFlow(0L)
    val rttMs: StateFlow<Long> = _rttMs.asStateFlow()

    private val _lastError = MutableStateFlow<String?>(null)
    val lastError: StateFlow<String?> = _lastError.asStateFlow()

    @Volatile private var baseBitrateBps = config.bitrateBps
    @Volatile private var currentBitrateBps = config.bitrateBps
    @Volatile private var thermalDegraded: Boolean = false
    @Volatile private var networkDegraded: Boolean = false

    fun start(projection: MediaProjection? = null) {
        activeProjection = projection
        Log.i(TAG, "[INFO] Stream session starting (target=${config.targetMode}, capture=${config.captureMode})")

        // 1. Configure hardware video encoder
        encoder.configure(
            EncoderConfig(
                codecMime = config.codecMime,
                encoderName = config.encoderName,
                width = config.width,
                height = config.height,
                fps = config.fps,
                bitrateBps = config.bitrateBps,
                iFrameIntervalSeconds = if (isLanMode) 1 else 2,
                lowLatency = config.lowLatency,
                useHighQualityVbr = config.useHighQualityVbr,
                maxBFrames = 0,
                preferHighProfile = true
            )
        )

        // 2. Initialize GPU compositor on its dedicated display-priority EGL render thread
        val thread = HandlerThread("livora-gl-render", android.os.Process.THREAD_PRIORITY_DISPLAY).apply { start() }
        val handler = Handler(thread.looper)
        glThread = thread
        glHandler = handler

        val initLatch = CountDownLatch(1)
        var initError: Throwable? = null
        handler.post {
            try {
                compositor.initialize(encoder.inputSurface())
                compositor.setOutputSize(config.width, config.height)
            } catch (t: Throwable) {
                initError = t
            } finally {
                initLatch.countDown()
            }
        }
        val initCompleted = initLatch.await(3, TimeUnit.SECONDS)
        if (!initCompleted) {
            runCatching { thread.quitSafely() }
            runCatching { encoder.release() }
            glHandler = null
            glThread = null
            throw IllegalStateException("EGL compositor initialization timed out")
        }
        initError?.let {
            Log.e(TAG, "[FAIL] EGL compositor init failed: ${it.message}", it)
            runCatching { thread.quitSafely() }
            runCatching { encoder.release() }
            glHandler = null
            glThread = null
            throw it
        }

        // 3. Start Screen (MediaProjection) or Camera2 facecam capture -> compositor
        if (config.captureMode == CaptureMode.CAMERA) {
            activeCaptureMode = CaptureMode.CAMERA
            cameraCaptureManager.start(compositor.screenInputSurface(), preferFront = true)
        } else {
            if (projection == null) {
                Log.e(TAG, "[FAIL] SCREEN mode requires non-null MediaProjection")
                throw IllegalStateException("MediaProjection token missing for screen capture")
            }
            activeCaptureMode = CaptureMode.SCREEN
            lastDisplayPortrait = isDisplayPortrait()
            hasExplicitContentSize = false
            // Check current rotation on start (in case game was already landscape) and notify PC
            val currentDispPortrait = isDisplayPortrait()
            Log.i(TAG, "[INFO] Starting screen capture: ${currentWidth}x${currentHeight} (portrait=$currentDispPortrait)")
            screenCaptureManager.start(
                projection = projection,
                outputSurface = compositor.screenInputSurface(),
                width = currentWidth,
                height = currentHeight,
                callbackHandler = glHandler,
                onContentResize = { contentW, contentH ->
                    if (!tornDown && activeCaptureMode == CaptureMode.SCREEN) {
                        hasExplicitContentSize = true
                        scheduleContentResize(contentW, contentH)
                    }
                },
                onContentVisibilityChanged = { visible ->
                    Log.i(TAG, "[INFO] Single-app capture visible=$visible")
                },
                onExternalStop = {
                    if (!tornDown) {
                        stateMachine.stopByUser()
                    }
                }
            )
            displayManager?.registerDisplayListener(displayListener, glHandler)
        }

        // 4. Wire encoder output to muxers + replay buffer (strict FIFO order via muxScope)
        rtmpMuxer?.setVideoResolution(currentWidth, currentHeight, config.fps)
        attachEncoderOutputListener(encoder, encoderGeneration.get())

        // 5. Start encoder and begin deadline-paced GL render loop into encoder Surface
        encoder.start()
        glRunning = true
        nextFrameDeadlineNs = System.nanoTime()
        glHandler?.post(glRenderRunnable)

        // 6. Start AAC encoder (for RTMP / local MP4) and dual-track PCM capture
        if (!isLanMode || mp4Muxer != null) {
            audioEncoder.configure(
                sampleRate = 48_000,
                channelCount = 2,
                bitrateBps = 192_000,
                listener = object : AudioEncoderOutputListener {
                    override fun onAudioOutputFormatChanged(format: android.media.MediaFormat) {
                        mp4Muxer?.setAudioFormat(format)
                    }
                    override fun onAudioEncodedFrame(data: ByteArray, presentationTimeUs: Long) {
                        when (stateMachine.state.value) {
                            is StreamState.Live, is StreamState.Degraded -> {
                                muxScope.launch {
                                    runCatching { rtmpMuxer?.writeAudio(data, presentationTimeUs) }
                                    runCatching { mp4Muxer?.writeAudio(data, presentationTimeUs) }
                                }
                            }
                            else -> {}
                        }
                    }
                    override fun onAudioEncoderError(cause: Throwable) {
                        Log.w(TAG, "[WARN] Audio encoder error: ${cause.message}")
                    }
                }
            )
            audioEncoder.start()
        }

        val gameStarted = if (config.enableGameAudio && projection != null) {
            gameAudioCapture.start(projection) == dev.livora.core.pipeline.GameAudioStatus.ACTIVE
        } else {
            false
        }
        val micStarted = if (config.enableMicAudio) {
            micAudioCapture.start()
        } else {
            false
        }
        micCaptureActive = micStarted
        audioMixer.clear()
        mp4Muxer?.setExpectAudio(gameStarted || micStarted)
        if (gameStarted || micStarted) {
            rtmpMuxer?.setAudioInfo(48_000, true)
        }

        // 7. Build TCP LAN muxer with real captured audio & camera descriptors
        if (destination is StreamDestination.TcpLanEndpoint) {
            val camCaps = if (activeCaptureMode == CaptureMode.CAMERA || cameraCaptureManager.hasPermission()) {
                runCatching { cameraCaptureManager.probeCapabilities() }.getOrNull()
            } else null

            val lanMuxer = TcpLanMuxer(
                helloParams = LanHelloParams(
                    transportMode = if (destination.isUsbTunnel) "usb" else "lan",
                    captureMode = if (activeCaptureMode == CaptureMode.CAMERA) "camera" else "screen",
                    videoMime = config.codecMime,
                    width = currentWidth,
                    height = currentHeight,
                    fps = config.fps,
                    gameAudioEnabled = gameStarted,
                    gameSampleRate = gameAudioCapture.sampleRate,
                    gameChannels = gameAudioCapture.channelCount,
                    micAudioEnabled = micStarted,
                    micSampleRate = micAudioCapture.sampleRate,
                    micChannels = micAudioCapture.channelCount,
                    cameraCapabilities = camCaps,
                    colorStandard = encoder.colorStandardName(),
                    colorRange = encoder.colorRangeName()
                ),
                controlListener = object : TcpLanControlListener {
                    override fun onConnected() {
                        stateMachine.onConnected()
                        // Always sync live currentWidth/currentHeight in case rotation happened during connect().
                        val w = currentWidth
                        val h = currentHeight
                        muxScope.launch {
                            runCatching {
                                tcpLanMuxer?.sendSessionHelloUpdate(
                                    width = w,
                                    height = h,
                                    colorStandard = encoder.colorStandardName(),
                                    colorRange = encoder.colorRangeName()
                                )
                            }
                            lastCodecConfig?.let { cfg ->
                                runCatching { tcpLanMuxer?.writeVideoConfig(cfg, 0L) }
                            }
                        }
                        encoder.requestKeyFrame()
                    }
                    override fun onDisconnected(reason: String) {
                        Log.w(TAG, "[WARN] LVR1 disconnected: $reason")
                        stateMachine.onNetworkLost()
                    }
                    override fun onRequestKeyFrame() {
                        encoder.requestKeyFrame()
                    }
                    override fun onSetBitrate(bps: Int) {
                        currentBitrateBps = bps
                        encoder.requestBitrateChange(bps)
                    }
                    override fun onSetCameraFacing(facing: String) {
                        cameraCaptureManager.setFacing(facing)
                    }
                    override fun onSetCameraZoom(zoomRatio: Float) {
                        cameraCaptureManager.setZoom(zoomRatio)
                    }
                    override fun onSetExposureComp(evSteps: Int) {
                        cameraCaptureManager.setExposureComp(evSteps)
                    }
                    override fun onSetTorch(enabled: Boolean) {
                        cameraCaptureManager.setTorch(enabled)
                    }
                    override fun onTriggerAutofocus() {
                        cameraCaptureManager.triggerAutofocus()
                    }
                    override fun onSetCaptureMode(mode: String) {
                        val target = if (mode.equals("camera", ignoreCase = true)) {
                            CaptureMode.CAMERA
                        } else {
                            CaptureMode.SCREEN
                        }
                        if (target == activeCaptureMode) return
                        if (target == CaptureMode.CAMERA) {
                            screenCaptureManager.stop()
                            activeProjection = null
                            if (cameraCaptureManager.start(compositor.screenInputSurface(), preferFront = true)) {
                                activeCaptureMode = CaptureMode.CAMERA
                            }
                        } else {
                            val proj = activeProjection ?: run {
                                Log.w(TAG, "[WARN] Cannot switch back to screen: MediaProjection token unavailable")
                                return
                            }
                            cameraCaptureManager.stop()
                            runCatching {
                                screenCaptureManager.start(
                                    projection = proj,
                                    outputSurface = compositor.screenInputSurface(),
                                    width = currentWidth,
                                    height = currentHeight,
                                    callbackHandler = glHandler,
                                    onContentResize = { contentW, contentH ->
                                        if (!tornDown && activeCaptureMode == CaptureMode.SCREEN) {
                                            hasExplicitContentSize = true
                                            scheduleContentResize(contentW, contentH)
                                        }
                                    },
                                    onExternalStop = {
                                        if (!tornDown) stateMachine.stopByUser()
                                    }
                                )
                                activeCaptureMode = CaptureMode.SCREEN
                            }.onFailure { e ->
                                Log.w(TAG, "[WARN] Failed to re-enable screen capture: ${e.message}")
                            }
                        }
                        encoder.requestKeyFrame()
                    }
                }
            )
            tcpLanMuxer = lanMuxer

            scope.launch {
                lanMuxer.measuredBitrateBps.collect { _measuredBitrateBps.value = it }
            }
            scope.launch {
                lanMuxer.rttMs.collect { _rttMs.value = it }
            }
        }

        // 8. Start optional local recording muxer
        val recPath = config.localRecordingPath
        if (mp4Muxer != null && recPath != null) {
            scope.launch {
                runCatching { mp4Muxer.connect(StreamDestination.LocalFile(recPath)) }
            }
        }

        // 9. Connect transport
        stateMachine.startConnecting()
        connectTransport()

        // 10. Start thermal governance & connectivity monitor (skip internet check in USB/LAN mode
        // so offline Wi-Fi LAN hotspots and adb reverse tunnels are never falsely torn down!)
        thermalGovernor.start()
        if (!isLanMode) {
            connectivityMonitor.start(this)
        }
    }

    private fun connectTransport() {
        scope.launch {
            try {
                when (destination) {
                    is StreamDestination.TcpLanEndpoint -> tcpLanMuxer?.connect(destination)
                    is StreamDestination.RtmpEndpoint -> rtmpMuxer?.connect(destination)
                    is StreamDestination.LocalFile -> stateMachine.onConnected()
                }
            } catch (e: Exception) {
                Log.e(TAG, "[FAIL] Initial connect failed: ${e.message}")
                _lastError.value = e.message?.takeIf { it.isNotBlank() } ?: "Connection failed"
                stateMachine.onConnectionTimeout()
            }
        }
    }

    private fun reconnectTransport() {
        reconnectAttemptJob?.cancel()
        reconnectAttemptJob = scope.launch {
            try {
                when (destination) {
                    is StreamDestination.TcpLanEndpoint -> {
                        val m = tcpLanMuxer ?: return@launch
                        m.disconnect()
                        m.connect(destination)
                        encoder.requestKeyFrame()
                        // TcpLanMuxer.connect() already calls controlListener.onConnected().
                    }
                    is StreamDestination.RtmpEndpoint -> {
                        val m = rtmpMuxer ?: return@launch
                        pendingRtmpReconnectFlush = true
                        m.disconnect()
                        m.connect(destination)
                        // Actual replay flush and onResumed() happen inside RtmpConnectionEvent.Connected.
                    }
                    is StreamDestination.LocalFile -> {}
                }
            } catch (e: Exception) {
                pendingRtmpReconnectFlush = false
                Log.w(TAG, "[WARN] Reconnect attempt failed: ${e.message}")
                stateMachine.onNetworkLost()
            }
        }
    }

    private fun onRtmpEvent(event: RtmpConnectionEvent) {
        when (event) {
            is RtmpConnectionEvent.Connected -> {
                _lastError.value = null
                networkDegraded = false
                if (pendingRtmpReconnectFlush) {
                    pendingRtmpReconnectFlush = false
                    val buffered = replayBuffer.drainForFlush(stalenessWindowMs = 10_000L)
                    muxScope.launch {
                        val m = rtmpMuxer ?: return@launch
                        for (frame in buffered) {
                            runCatching {
                                m.writeVideo(frame.data, frame.presentationTimeUs, frame.isKeyFrame)
                            }
                        }
                    }
                }
                encoder.requestKeyFrame()
                stateMachine.onConnected()
            }
            is RtmpConnectionEvent.Disconnected -> stateMachine.onNetworkLost()
            is RtmpConnectionEvent.Failed -> {
                pendingRtmpReconnectFlush = false
                _lastError.value = "Connection failed: ${event.reason}"
                stateMachine.onNetworkLost()
            }
            is RtmpConnectionEvent.AuthRejected -> {
                pendingRtmpReconnectFlush = false
                _lastError.value = "Stream key rejected. Check your URL and Stream Key in Setup."
                stateMachine.endWithApplicationRejection(EndCause.AUTH_REJECTED)
            }
            is RtmpConnectionEvent.BitrateUpdate -> {
                _measuredBitrateBps.value = event.bitrateBps
                Log.i(TAG, "[INFO] RTMP measured bitrate: ${event.bitrateBps / 1000}kbps")
            }
        }
    }

    private fun onStateChanged(state: StreamState) {
        Log.i(TAG, "[INFO] Session state -> ${state::class.simpleName}")
        when (state) {
            is StreamState.Reconnecting -> {
                reconnectAttemptJob?.cancel()
                reconnectAttemptJob = scope.launch {
                    kotlinx.coroutines.delay(state.nextAttemptInMs)
                    if (!tornDown) reconnectTransport()
                }
            }
            is StreamState.Ended -> teardown()
            else -> {}
        }
    }

    fun saveInstantClip(onComplete: (Result<java.io.File>) -> Unit) {
        val snapshot = replayBuffer.snapshot()
        scope.launch {
            val result = clipExporter.exportClip(snapshot, encoder.outputFormat)
            onComplete(result)
        }
    }

    fun isMicMuted(): Boolean = micMuted || !config.enableMicAudio

    fun toggleMicMute(): Boolean {
        micMuted = !micMuted
        Log.i(TAG, "[INFO] Mic mute toggled -> $micMuted")
        return micMuted
    }

    fun isGameMuted(): Boolean = gameMuted || !config.enableGameAudio

    fun toggleGameMute(): Boolean {
        gameMuted = !gameMuted
        Log.i(TAG, "[INFO] Game mute toggled -> $gameMuted")
        return gameMuted
    }

    fun isPaused(): Boolean = streamPaused

    fun togglePause(): Boolean {
        streamPaused = !streamPaused
        compositor.paused = streamPaused
        Log.i(TAG, "[INFO] Stream pause toggled -> $streamPaused")
        return streamPaused
    }

    fun micGainPercent(): Int = micGainPercent

    fun setMicGainPercent(percent: Int) {
        micGainPercent = percent.coerceIn(0, 200)
        Log.i(TAG, "[INFO] Mic gain -> ${micGainPercent}%")
    }

    fun gameGainPercent(): Int = gameGainPercent

    fun setGameGainPercent(percent: Int) {
        gameGainPercent = percent.coerceIn(0, 200)
        Log.i(TAG, "[INFO] Game audio gain -> ${gameGainPercent}%")
    }

    fun targetBitrateMbps(): Int = (currentBitrateBps / 1_000_000).coerceAtLeast(1)

    fun setLiveBitrateMbps(mbps: Int) {
        val clamped = mbps.coerceIn(1, 100)
        val bps = clamped * 1_000_000
        baseBitrateBps = bps
        currentBitrateBps = bps
        encoder.requestBitrateChange(currentBitrateBps)
        Log.i(TAG, "[INFO] Live bitrate changed -> ${clamped} Mbps")
    }

    private fun scalePcm16(pcm: ByteArray, gainPercent: Int): ByteArray {
        val factor = gainPercent / 100f
        val out = ByteArray(pcm.size)
        val src = java.nio.ByteBuffer.wrap(pcm).order(java.nio.ByteOrder.LITTLE_ENDIAN)
        val dst = java.nio.ByteBuffer.wrap(out).order(java.nio.ByteOrder.LITTLE_ENDIAN)
        var i = 0
        while (i + 1 < pcm.size) {
            val s = (src.getShort(i) * factor).toInt()
                .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
            dst.putShort(i, s.toShort())
            i += 2
        }
        return out
    }

    fun readBatteryTempC(): Float? {
        return runCatching {
            val intent = context.applicationContext.registerReceiver(
                null,
                android.content.IntentFilter(android.content.Intent.ACTION_BATTERY_CHANGED)
            )
            val raw = intent?.getIntExtra(android.os.BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE)
                ?: Int.MIN_VALUE
            if (raw > 0) raw / 10f else null
        }.getOrNull()
    }

    fun liveResolution(): String = "${currentWidth}x${currentHeight}"

    fun targetFps(): Int = config.fps

    fun codecLabel(): String = if (config.codecMime.contains("hevc", ignoreCase = true)) "HEVC" else "H.264"

    fun gameAudioEnabled(): Boolean = !isGameMuted()

    fun stop() {
        if (stateMachine.state.value is StreamState.Idle) {
            // Startup failed before startConnecting() -- tear down any allocated resources directly.
            teardown()
        } else {
            stateMachine.stopByUser()
        }
    }

    override fun onDegradationStepChanged(step: DegradationStep, headroom: Float) {
        when (step) {
            DegradationStep.NONE, DegradationStep.OVERLAYS_REDUCED -> {
                thermalDegraded = false
                if (currentBitrateBps != baseBitrateBps) {
                    currentBitrateBps = baseBitrateBps
                    encoder.requestBitrateChange(baseBitrateBps)
                    Log.i(TAG, "[INFO] Thermal recovered ($step): restored bitrate to ${baseBitrateBps / 1000}kbps")
                } else {
                    Log.i(TAG, "[INFO] Thermal step: $step")
                }
                if (!networkDegraded) {
                    stateMachine.onRecovered()
                }
            }
            DegradationStep.BITRATE_REDUCED -> {
                thermalDegraded = true
                val factor = ThermalGovernor.bitrateFactorFor(config.thermalMode)
                if (factor < 1.0f) {
                    val target = (baseBitrateBps * factor).roundToInt()
                    if (currentBitrateBps != target) {
                        currentBitrateBps = target
                        encoder.requestBitrateChange(target)
                        Log.w(TAG, "[WARN] Thermal degradation applied: $step (${target / 1000}kbps)")
                    }
                    stateMachine.onDegraded("bitrate reduced to ${target / 1000}kbps")
                }
            }
            DegradationStep.FPS_CAPPED_30 -> {
                thermalDegraded = true
                val factor = ThermalGovernor.bitrateFactorFor(config.thermalMode)
                if (factor < 1.0f) {
                    val target = (baseBitrateBps * factor).roundToInt()
                    if (currentBitrateBps != target) {
                        currentBitrateBps = target
                        encoder.requestBitrateChange(target)
                    }
                }
                Log.w(TAG, "[WARN] Thermal degradation applied: $step")
                // Dynamic surface FPS throttling is not yet applied mid-session;
                // lower bitrate and warn user so they can drop FPS or mode if needed.
                stateMachine.onDegraded("Thermal warning: consider switching to 30 fps or Cool mode")
            }
            DegradationStep.USER_ACTION_REQUIRED -> {
                thermalDegraded = true
                val factor = ThermalGovernor.bitrateFactorFor(config.thermalMode)
                if (factor < 1.0f) {
                    val target = (baseBitrateBps * factor).roundToInt()
                    if (currentBitrateBps != target) {
                        currentBitrateBps = target
                        encoder.requestBitrateChange(target)
                    }
                }
                Log.w(TAG, "[WARN] Thermal degradation applied: $step")
                stateMachine.onDegraded("Device hot -- lower bitrate or pause stream to cool down")
            }
        }
    }

    override fun onNetworkAvailable(type: NetworkType) {
        networkDegraded = false
        Log.i(TAG, "[INFO] Network restored: $type")
        stateMachine.onNetworkAvailable()
    }

    override fun onNetworkLost() {
        stateMachine.onNetworkLost()
    }

    override fun onNetworkDegraded() {
        networkDegraded = true
        stateMachine.onDegraded("network degraded")
    }

    private fun isDisplayPortrait(): Boolean {
        return try {
            val defaultDisplay = displayManager?.getDisplay(Display.DEFAULT_DISPLAY)
            val rotation = defaultDisplay?.rotation ?: run {
                val wm = context.applicationContext.getSystemService(Context.WINDOW_SERVICE) as WindowManager
                @Suppress("DEPRECATION")
                wm.defaultDisplay.rotation
            }
            rotation == Surface.ROTATION_0 || rotation == Surface.ROTATION_180
        } catch (_: Exception) {
            val dm = context.applicationContext.resources.displayMetrics
            dm.heightPixels >= dm.widthPixels
        }
    }

    private fun readRealDisplaySize(): Pair<Int, Int> {
        return try {
            val defaultDisplay = displayManager?.getDisplay(Display.DEFAULT_DISPLAY)
            if (defaultDisplay != null) {
                val mode = defaultDisplay.mode
                if (mode != null && mode.physicalWidth > 0 && mode.physicalHeight > 0) {
                    return mode.physicalWidth to mode.physicalHeight
                }
                val dm = DisplayMetrics()
                @Suppress("DEPRECATION")
                defaultDisplay.getRealMetrics(dm)
                if (dm.widthPixels > 0 && dm.heightPixels > 0) {
                    return dm.widthPixels to dm.heightPixels
                }
            }
            val dm = context.applicationContext.resources.displayMetrics
            dm.widthPixels to dm.heightPixels
        } catch (_: Exception) {
            val dm = context.applicationContext.resources.displayMetrics
            dm.widthPixels to dm.heightPixels
        }
    }

    private fun attachEncoderOutputListener(targetEncoder: MediaCodecVideoEncoder, gen: Int) {
        targetEncoder.setOutputListener(object : EncoderOutputListener {
            override fun onOutputFormatChanged(format: android.media.MediaFormat) {
                if (gen != encoderGeneration.get()) return
                mp4Muxer?.setVideoFormat(format)
                rtmpMuxer?.setVideoInfoFromFormat(format)
            }

            override fun onCodecConfig(data: ByteArray, presentationTimeUs: Long) {
                if (gen != encoderGeneration.get() || resizing) return
                lastCodecConfig = data.copyOf()
                rtmpMuxer?.setVideoInfoFromAnnexB(data)
                muxScope.launch {
                    if (gen != encoderGeneration.get()) return@launch
                    runCatching { tcpLanMuxer?.writeVideoConfig(data, presentationTimeUs) }
                }
            }

            override fun onEncodedFrame(data: ByteArray, presentationTimeUs: Long, isKeyFrame: Boolean) {
                if (resizing || gen != encoderGeneration.get()) return
                val frame = ReplayBuffer.EncodedFrame(data, presentationTimeUs, isKeyFrame)

                when (stateMachine.state.value) {
                    is StreamState.Live, is StreamState.Degraded -> {
                        muxScope.launch {
                            if (gen != encoderGeneration.get()) return@launch
                            if (isLanMode) {
                                runCatching {
                                    tcpLanMuxer?.writeVideo(data, presentationTimeUs, isKeyFrame)
                                }.onFailure { e ->
                                    Log.w(TAG, "[WARN] LVR1 write failed: ${e.message}")
                                    stateMachine.onNetworkLost()
                                }
                            } else {
                                runCatching {
                                    rtmpMuxer?.writeVideo(data, presentationTimeUs, isKeyFrame)
                                }.onFailure { e ->
                                    Log.w(TAG, "[WARN] RTMP write failed: ${e.message}")
                                    stateMachine.onNetworkLost()
                                }
                            }
                        }
                        replayBuffer.push(frame)
                        if (mp4Muxer != null) {
                            muxScope.launch {
                                if (gen != encoderGeneration.get()) return@launch
                                runCatching { mp4Muxer.writeVideo(data, presentationTimeUs, isKeyFrame) }
                            }
                        }
                    }
                    is StreamState.Reconnecting -> {
                        replayBuffer.push(frame)
                    }
                    else -> {}
                }
            }

            override fun onEndOfStream() {
                if (gen != encoderGeneration.get()) return
                Log.i(TAG, "[INFO] Encoder end of stream")
            }

            override fun onEncoderError(cause: Throwable) {
                if (resizing || gen != encoderGeneration.get()) return
                Log.e(TAG, "[FAIL] Fatal encoder error: ${cause.message}")
                stateMachine.onEncoderFatal()
            }
        })
    }

    private fun scheduleContentResize(contentW: Int, contentH: Int) {
        val h = glHandler ?: return
        contentResizePendingRunnable?.let { h.removeCallbacks(it) }
        val r = Runnable {
            if (!tornDown && activeCaptureMode == CaptureMode.SCREEN) {
                handleContentResize(contentW, contentH)
            }
        }
        contentResizePendingRunnable = r
        h.postDelayed(r, 120L)
    }

    /**
     * Handle Android 14/15 single-app `onCapturedContentResize(width, height)` directly.
     * Ensures BGMI / landscape apps / split-screen windows fit accurately with zero black borders.
     */
    private fun handleContentResize(contentW: Int, contentH: Int) {
        if (tornDown || resizing || contentW <= 0 || contentH <= 0) return
        lastDisplayPortrait = contentH >= contentW
        val (newW, newH) = StreamSessionConfig.fitDisplayAspect(
            config.width, config.height, contentW, contentH
        )
        resizeCaptureLocked(newW, newH, reason = "content resize ${contentW}x${contentH}")
    }

    /**
     * Seamlessly reconfigures VirtualDisplay, OpenGL ES compositor, and MediaCodec encoder
     * when the phone rotates between portrait and landscape (e.g. launching BGMI/PUBG).
     * Runs on `glHandler` so EGL context affinity is strictly preserved.
     */
    private fun handleOrientationChange(isPortrait: Boolean) {
        if (tornDown || resizing) return
        val (rawW, rawH) = readRealDisplaySize()
        // Ensure rawW/rawH match the detected rotation even if metrics lag slightly.
        val dispW = if (isPortrait) minOf(rawW, rawH) else maxOf(rawW, rawH)
        val dispH = if (isPortrait) maxOf(rawW, rawH) else minOf(rawW, rawH)
        val (newW, newH) = StreamSessionConfig.fitDisplayAspect(
            config.width, config.height, dispW, dispH
        )
        resizeCaptureLocked(newW, newH, reason = "orientation portrait=$isPortrait")
    }

    private fun resizeCaptureLocked(newW: Int, newH: Int, reason: String) {
        // RTMP platforms (YouTube, Kick, Twitch) require a fixed 16:9 canvas with zero mid-stream
        // SPS/PPS resolution flips. VirtualDisplay auto-mirrors & scales rotation inside the fixed frame.
        if (!isLanMode) return
        if (tornDown || resizing || (newW == currentWidth && newH == currentHeight)) return

        resizing = true
        glRunning = false
        glHandler?.removeCallbacks(glRenderRunnable)
        // Bump generation BEFORE releasing old encoder so zero stale packets slip past SESSION_HELLO.
        val nextGen = encoderGeneration.incrementAndGet()
        lastCodecConfig = null
        Log.i(TAG, "[INFO] Rotating live capture ($reason): ${currentWidth}x${currentHeight} -> ${newW}x${newH} (gen=$nextGen)")

        try {
            val oldEncoder = encoder
            val oldCompositor = compositor
            runCatching { oldEncoder.signalEndOfInput() }
            runCatching { oldCompositor.release() }
            runCatching { oldEncoder.release() }

            if (tornDown) return
            val newEncoder = MediaCodecVideoEncoder()
            newEncoder.configure(
                EncoderConfig(
                    codecMime = config.codecMime,
                    encoderName = config.encoderName,
                    width = newW,
                    height = newH,
                    fps = config.fps,
                    bitrateBps = currentBitrateBps,
                    iFrameIntervalSeconds = if (isLanMode) 1 else 2,
                    lowLatency = config.lowLatency,
                    useHighQualityVbr = config.useHighQualityVbr,
                    maxBFrames = 0,
                    preferHighProfile = true
                )
            )
            attachEncoderOutputListener(newEncoder, nextGen)

            val newCompositor = OpenGLCompositorImpl()
            newCompositor.initialize(newEncoder.inputSurface())
            newCompositor.setOutputSize(newW, newH)
            newCompositor.paused = streamPaused

            screenCaptureManager.resize(newW, newH, newCompositor.screenInputSurface())

            // Queue SESSION_HELLO on the single-threaded muxScope BEFORE starting newEncoder
            // so the PC decoder always restarts BEFORE the new SPS/PPS and IDR arrive.
            val helloLatch = CountDownLatch(1)
            val std = newEncoder.colorStandardName()
            val rng = newEncoder.colorRangeName()
            muxScope.launch {
                runCatching {
                    tcpLanMuxer?.sendSessionHelloUpdate(
                        width = newW,
                        height = newH,
                        colorStandard = std,
                        colorRange = rng
                    )
                }
                helloLatch.countDown()
            }
            helloLatch.await(300, TimeUnit.MILLISECONDS)

            encoder = newEncoder
            compositor = newCompositor
            currentWidth = newW
            currentHeight = newH
            rtmpMuxer?.setVideoResolution(newW, newH, config.fps)

            if (tornDown) {
                runCatching { newCompositor.release() }
                runCatching { newEncoder.release() }
                return
            }
            newEncoder.start()
            newEncoder.requestKeyFrame()
            Log.i(TAG, "[PASS] Live rotation complete: ${newW}x${newH}")
        } catch (t: Throwable) {
            Log.e(TAG, "[FAIL] Live rotation failed: ${t.message}", t)
            stateMachine.onEncoderFatal()
        } finally {
            resizing = false
            if (!tornDown) {
                glRunning = true
                nextFrameDeadlineNs = System.nanoTime()
                glHandler?.post(glRenderRunnable)
            }
        }
    }

    private val sessionLifecycleLock = Any()

    private fun teardown() {
        synchronized(sessionLifecycleLock) {
            if (tornDown) return
            tornDown = true
        }
        Log.i(TAG, "[INFO] Session teardown")
        reconnectAttemptJob?.cancel()
        reconnectAttemptJob = null
        pendingRtmpReconnectFlush = false
        glRunning = false
        rotationPendingRunnable?.let { glHandler?.removeCallbacks(it) }
        contentResizePendingRunnable?.let { glHandler?.removeCallbacks(it) }
        glHandler?.removeCallbacks(glRenderRunnable)
        runCatching { displayManager?.unregisterDisplayListener(displayListener) }
        thermalGovernor.stop()
        connectivityMonitor.stop()
        gameAudioCapture.stop()
        micAudioCapture.stop()
        micCaptureActive = false
        lastMicPacketMs = 0L
        _micSilenced.value = false
        audioMixer.clear()
        audioEncoder.release()
        encoder.signalEndOfInput()
        cameraCaptureManager.stop()
        screenCaptureManager.stop()
        activeProjection = null
        val cleanupScope = CoroutineScope(Dispatchers.IO + SupervisorJob())
        cleanupScope.launch {
            runCatching { tcpLanMuxer?.disconnect() }
            runCatching { tcpLanMuxer?.release() }
            runCatching { rtmpMuxer?.disconnect() }
            runCatching { mp4Muxer?.disconnect() }
            replayBuffer.clear()
            val h = glHandler
            val t = glThread
            if (h != null && t != null) {
                val relLatch = CountDownLatch(1)
                h.post {
                    runCatching { compositor.release() }
                    relLatch.countDown()
                }
                relLatch.await(1, TimeUnit.SECONDS)
                t.quitSafely()
            }
            glHandler = null
            glThread = null
            encoder.release()
            stateMachine.release()
            scope.cancel()
            muxScope.cancel()
            cleanupScope.cancel()
        }
    }
}
