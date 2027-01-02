package dev.livora.ui.viewmodel

import android.app.Application
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import dev.livora.LivoraApp
import dev.livora.core.pipeline.StreamDestination
import dev.livora.core.probe.DeviceProfile
import dev.livora.core.reliability.EndCause
import dev.livora.core.reliability.StreamState
import dev.livora.core.service.OverlayAction
import dev.livora.core.service.OverlayControllerService
import dev.livora.core.service.OverlayTelemetry
import dev.livora.core.service.StreamingForegroundService
import dev.livora.core.session.CaptureMode
import dev.livora.core.session.ChatOverlayConfig
import dev.livora.core.session.ChatOverlayStore
import dev.livora.core.session.ChatPlatform
import dev.livora.core.session.SavedStreamProfile
import dev.livora.core.session.StreamPlatform
import dev.livora.core.session.StreamPreset
import dev.livora.core.session.StreamProfileStore
import dev.livora.core.session.StreamSession
import dev.livora.core.session.StreamSessionConfig
import dev.livora.core.session.StreamTargetMode
import dev.livora.core.session.ThermalMode
import dev.livora.core.session.VideoCodecChoice
import dev.livora.data.prefs.StreamKeyStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private const val TAG = "[LivoraStreamVM]"
private const val PREFS_PC_LINK = "livora_pc_link"
private const val KEY_PC_HOST = "pc_host"
private const val KEY_PC_PORT = "pc_port"
private const val KEY_ENABLE_OVERLAY = "enable_overlay"
private const val DEFAULT_PC_PORT = 19870

data class StreamUiState(
    val availablePresets: List<StreamPreset> = emptyList(),
    val selectedPreset: StreamPreset? = null,
    val targetMode: StreamTargetMode = StreamTargetMode.PC_USB,
    val captureMode: CaptureMode = CaptureMode.SCREEN,
    val pcHost: String = "",
    val pcPort: Int = DEFAULT_PC_PORT,
    val enableGameAudio: Boolean = true,
    val enableMicAudio: Boolean = true,
    val hasStreamKey: Boolean = false,
    val selectedPlatform: StreamPlatform = StreamPlatform.YOUTUBE,
    val platformSaved: Map<StreamPlatform, Boolean> = emptyMap(),
    val rtmpUrl: String = StreamPlatform.YOUTUBE.defaultUrl,

    // Phase 4A user-unlocked performance controls (real hardware-probed values)
    val codecChoice: VideoCodecChoice = VideoCodecChoice.H264,
    val hevcSupported: Boolean = false,
    val selectedFps: Int = 60,
    val maxDisplayFps: Int = 60,
    val customBitrateMbps: Int = 45,
    val thermalMode: ThermalMode = ThermalMode.BALANCED,

    // Live session stats (real values only -- no mocks)
    val streamState: StreamState = StreamState.Idle,
    val sessionStartMs: Long = 0L,
    val measuredBitrateKbps: Long = 0L,
    val rttMs: Long = 0L,
    val thermalWarning: String? = null,

    val enableLocalRecording: Boolean = false,
    val enableOverlay: Boolean = true,
    val chatConfig: ChatOverlayConfig = ChatOverlayConfig(),
    val savedProfiles: List<SavedStreamProfile> = emptyList(),
    val error: String? = null
)

class StreamViewModel(application: Application) : AndroidViewModel(application) {

    private val app = application as LivoraApp
    private val streamKeyStore = StreamKeyStore(application)
    private val chatOverlayStore = ChatOverlayStore(application)
    private val profileStore = StreamProfileStore(application)
    private val pcPrefs = application.getSharedPreferences(PREFS_PC_LINK, Context.MODE_PRIVATE)

    private val _uiState = MutableStateFlow(
        StreamUiState(
            pcHost = pcPrefs.getString(KEY_PC_HOST, "") ?: "",
            pcPort = pcPrefs.getInt(KEY_PC_PORT, DEFAULT_PC_PORT),
            enableOverlay = pcPrefs.getBoolean(KEY_ENABLE_OVERLAY, true),
            chatConfig = chatOverlayStore.load(),
            savedProfiles = profileStore.loadAll()
        )
    )
    val uiState: StateFlow<StreamUiState> = _uiState.asStateFlow()

    private var activeSession: StreamSession? = null
    private var latestProfile: DeviceProfile? = null
    private var stateJob: kotlinx.coroutines.Job? = null
    private var bitrateJob: kotlinx.coroutines.Job? = null
    private var rttJob: kotlinx.coroutines.Job? = null
    private var errorJob: kotlinx.coroutines.Job? = null
    private var micSilencedJob: kotlinx.coroutines.Job? = null
    private var notifJob: kotlinx.coroutines.Job? = null

    private fun cancelSessionJobs() {
        stateJob?.cancel()
        bitrateJob?.cancel()
        rttJob?.cancel()
        errorJob?.cancel()
        micSilencedJob?.cancel()
        notifJob?.cancel()
        stateJob = null
        bitrateJob = null
        rttJob = null
        errorJob = null
        micSilencedJob = null
        notifJob = null
    }

    init {
        // Load EncryptedSharedPreferences & hardware codec/display probes off the main thread.
        viewModelScope.launch(Dispatchers.IO) {
            val platform = runCatching { streamKeyStore.selectedPlatform() }.getOrDefault(StreamPlatform.YOUTUBE)
            val savedMap = StreamPlatform.entries.associateWith { p ->
                runCatching { streamKeyStore.hasCredentials(p) }.getOrDefault(false)
            }
            val savedUrl = runCatching { streamKeyStore.rtmpUrl(platform) }.getOrNull() ?: platform.defaultUrl
            val hevcOk = StreamSessionConfig.hasHardwareHevcEncoder()
            val maxHz = StreamSessionConfig.maxDisplayRefreshRate(application)
            _uiState.update {
                it.copy(
                    selectedPlatform = platform,
                    platformSaved = savedMap,
                    hasStreamKey = savedMap[platform] == true,
                    rtmpUrl = savedUrl,
                    hevcSupported = hevcOk,
                    maxDisplayFps = maxHz
                )
            }
        }

        app.deviceProfileStore.profile.onEach { profile ->
            if (profile != null) {
                latestProfile = profile
                val presets = StreamSessionConfig.presetsForMode(profile, _uiState.value.targetMode)
                val first = presets.firstOrNull()
                _uiState.update {
                    val rawMbps = first?.bitrateBps?.div(1_000_000) ?: it.customBitrateMbps
                    val clampedMbps = if (it.targetMode == StreamTargetMode.RTMP_ONLY) {
                        rawMbps.coerceIn(it.selectedPlatform.minBitrateMbps, it.selectedPlatform.maxBitrateMbps)
                    } else {
                        rawMbps.coerceIn(5, 100)
                    }
                    it.copy(
                        availablePresets = presets,
                        selectedPreset = first,
                        selectedFps = first?.fps ?: it.selectedFps,
                        customBitrateMbps = clampedMbps
                    )
                }
            }
        }.launchIn(viewModelScope)

        StreamingForegroundService.stopRequests.onEach {
            if (activeSession != null) {
                Log.i(TAG, "[INFO] Stopping active session from notification action")
                stopStream(getApplication())
            }
        }.launchIn(viewModelScope)

        StreamingForegroundService.clipRequests.onEach {
            if (activeSession != null) {
                triggerInstantClip { msg ->
                    val mainHandler = android.os.Handler(android.os.Looper.getMainLooper())
                    mainHandler.post {
                        android.widget.Toast.makeText(getApplication(), msg, android.widget.Toast.LENGTH_SHORT).show()
                    }
                }
            }
        }.launchIn(viewModelScope)

        StreamingForegroundService.micToggleRequests.onEach {
            val session = activeSession ?: return@onEach
            session.toggleMicMute()
            pushLiveNotification(getApplication())
            pushOverlayTelemetry()
        }.launchIn(viewModelScope)

        OverlayControllerService.actionRequests.onEach { action ->
            val session = activeSession ?: return@onEach
            val ctx = getApplication<Application>()
            when (action) {
                OverlayAction.TOGGLE_MIC -> {
                    session.toggleMicMute()
                    pushLiveNotification(ctx)
                    pushOverlayTelemetry()
                }
                OverlayAction.TOGGLE_GAME -> {
                    session.toggleGameMute()
                    pushLiveNotification(ctx)
                    pushOverlayTelemetry()
                }
                OverlayAction.SAVE_CLIP -> {
                    triggerInstantClip { msg ->
                        android.os.Handler(android.os.Looper.getMainLooper()).post {
                            android.widget.Toast.makeText(ctx, msg, android.widget.Toast.LENGTH_SHORT).show()
                        }
                    }
                }
                OverlayAction.TOGGLE_PAUSE -> {
                    session.togglePause()
                    pushLiveNotification(ctx)
                    pushOverlayTelemetry()
                }
                OverlayAction.STOP_STREAM -> {
                    Log.i(TAG, "[INFO] Stopping active session from floating overlay")
                    stopStream(ctx)
                }
                is OverlayAction.SET_MIC_GAIN -> {
                    session.setMicGainPercent(action.percent)
                    pushOverlayTelemetry()
                }
                is OverlayAction.SET_GAME_GAIN -> {
                    session.setGameGainPercent(action.percent)
                    pushOverlayTelemetry()
                }
                is OverlayAction.SET_LIVE_BITRATE_MBPS -> {
                    session.setLiveBitrateMbps(action.mbps)
                    pushOverlayTelemetry()
                }
            }
        }.launchIn(viewModelScope)
    }

    fun selectPreset(preset: StreamPreset) {
        _uiState.update {
            val rawMbps = preset.bitrateBps / 1_000_000
            val clampedMbps = if (it.targetMode == StreamTargetMode.RTMP_ONLY) {
                rawMbps.coerceIn(it.selectedPlatform.minBitrateMbps, it.selectedPlatform.maxBitrateMbps)
            } else {
                rawMbps.coerceIn(5, 100)
            }
            it.copy(
                selectedPreset = preset,
                selectedFps = preset.fps,
                customBitrateMbps = clampedMbps
            )
        }
    }

    fun setCodecChoice(choice: VideoCodecChoice) {
        _uiState.update { current ->
            val safeChoice = if (choice == VideoCodecChoice.HEVC && !current.hevcSupported) {
                VideoCodecChoice.H264
            } else {
                choice
            }
            current.copy(codecChoice = safeChoice)
        }
    }

    fun setSelectedFps(fps: Int) {
        _uiState.update { it.copy(selectedFps = fps.coerceIn(30, 120)) }
    }

    fun setCustomBitrateMbps(mbps: Int) {
        _uiState.update { current ->
            val clamped = if (current.targetMode == StreamTargetMode.RTMP_ONLY) {
                mbps.coerceIn(current.selectedPlatform.minBitrateMbps, current.selectedPlatform.maxBitrateMbps)
            } else {
                mbps.coerceIn(5, 100)
            }
            current.copy(customBitrateMbps = clamped)
        }
    }

    fun setThermalMode(mode: ThermalMode) {
        _uiState.update { it.copy(thermalMode = mode) }
    }

    fun setTargetMode(mode: StreamTargetMode) {
        val profile = latestProfile
        _uiState.update { current ->
            val presets = if (profile != null) {
                StreamSessionConfig.presetsForMode(profile, mode)
            } else {
                current.availablePresets
            }
            val p = current.selectedPlatform
            val nextFps = if (mode == StreamTargetMode.RTMP_ONLY) {
                current.selectedFps.coerceAtMost(60)
            } else {
                current.selectedFps
            }
            val nextBitrate = if (mode == StreamTargetMode.RTMP_ONLY) {
                p.defaultBitrateMbps
            } else {
                (presets.firstOrNull()?.bitrateBps?.div(1_000_000) ?: current.customBitrateMbps).coerceIn(5, 100)
            }
            current.copy(
                targetMode = mode,
                availablePresets = presets,
                selectedPreset = presets.firstOrNull() ?: current.selectedPreset,
                selectedFps = nextFps,
                customBitrateMbps = nextBitrate,
                error = null
            )
        }
    }

    fun selectPlatform(platform: StreamPlatform) {
        viewModelScope.launch(Dispatchers.IO) {
            runCatching { streamKeyStore.saveSelectedPlatform(platform) }
            val savedUrl = runCatching { streamKeyStore.rtmpUrl(platform) }.getOrNull() ?: platform.defaultUrl
            val hasCreds = runCatching { streamKeyStore.hasCredentials(platform) }.getOrDefault(false)
            _uiState.update { current ->
                current.copy(
                    selectedPlatform = platform,
                    rtmpUrl = savedUrl,
                    hasStreamKey = hasCreds,
                    platformSaved = current.platformSaved + (platform to hasCreds),
                    selectedFps = current.selectedFps.coerceAtMost(60),
                    customBitrateMbps = if (current.targetMode == StreamTargetMode.RTMP_ONLY) {
                        platform.defaultBitrateMbps
                    } else {
                        current.customBitrateMbps
                    },
                    error = null
                )
            }
        }
    }

    /**
     * Prepare UI state for automatic USB plug-and-play launch triggered by `livora-pc`
     * via `dev.livora.ACTION_USB_CAPTURE`. Picks the highest sustained USB Capture Card preset.
     */
    fun prepareUsbAutoLaunch(port: Int, profile: DeviceProfile) {
        latestProfile = profile
        val validPort = port.takeIf { it in 1..65535 } ?: DEFAULT_PC_PORT
        pcPrefs.edit().putInt(KEY_PC_PORT, validPort).apply()
        val usbPresets = StreamSessionConfig.availableUsbPresets(profile)
        val first = usbPresets.firstOrNull()
        _uiState.update {
            it.copy(
                targetMode = StreamTargetMode.PC_USB,
                captureMode = CaptureMode.SCREEN,
                pcPort = validPort,
                availablePresets = usbPresets,
                selectedPreset = first,
                selectedFps = first?.fps ?: it.selectedFps,
                customBitrateMbps = (first?.bitrateBps?.div(1_000_000) ?: it.customBitrateMbps).coerceIn(5, 100),
                enableGameAudio = true,
                enableMicAudio = true,
                error = null
            )
        }
    }

    fun setCaptureMode(mode: CaptureMode) {
        _uiState.update { it.copy(captureMode = mode, error = null) }
    }

    /** Start a Camera2 facecam session directly (no MediaProjection dialog required). */
    fun startCameraSession(profile: DeviceProfile, context: Context): Boolean {
        return startSession(projection = null, profile = profile, context = context)
    }

    fun setPcEndpoint(host: String, portText: String) {
        val trimmedHost = host.trim()
        val parsedPort = portText.trim().toIntOrNull()?.takeIf { it in 1..65535 }
            ?: _uiState.value.pcPort
        pcPrefs.edit()
            .putString(KEY_PC_HOST, trimmedHost)
            .putInt(KEY_PC_PORT, parsedPort)
            .apply()
        _uiState.update { it.copy(pcHost = trimmedHost, pcPort = parsedPort, error = null) }
    }

    fun setGameAudio(enabled: Boolean) {
        _uiState.update { it.copy(enableGameAudio = enabled) }
    }

    fun setMicAudio(enabled: Boolean) {
        _uiState.update { it.copy(enableMicAudio = enabled) }
    }

    fun setLocalRecording(enabled: Boolean) {
        _uiState.update { it.copy(enableLocalRecording = enabled) }
    }

    fun setOverlayEnabled(enabled: Boolean) {
        pcPrefs.edit().putBoolean(KEY_ENABLE_OVERLAY, enabled).apply()
        _uiState.update { it.copy(enableOverlay = enabled) }
    }

    fun updateChatConfig(config: ChatOverlayConfig) {
        chatOverlayStore.save(config)
        _uiState.update { it.copy(chatConfig = config) }
        if (activeSession != null) {
            runCatching { getApplication<Application>().startService(OverlayControllerService.refreshChatIntent(getApplication())) }
        }
    }

    fun handleSharedLink(text: String): String? {
        val videoId = ChatOverlayConfig.extractYouTubeVideoId(text) ?: return null
        val updated = _uiState.value.chatConfig.copy(
            platform = ChatPlatform.YOUTUBE,
            youtubeInput = videoId
        )
        updateChatConfig(updated)
        return videoId
    }

    fun saveCurrentProfile(name: String) {
        val trimmed = name.trim()
        if (trimmed.isEmpty()) return
        val ui = _uiState.value
        val profile = SavedStreamProfile(
            id = trimmed.lowercase().replace(Regex("[^a-z0-9]+"), "_").trim('_').ifEmpty { System.currentTimeMillis().toString() },
            name = trimmed,
            targetMode = ui.targetMode,
            platform = ui.selectedPlatform,
            captureMode = ui.captureMode,
            codecChoice = ui.codecChoice,
            fps = ui.selectedFps,
            bitrateMbps = ui.customBitrateMbps,
            thermalMode = ui.thermalMode,
            enableGameAudio = ui.enableGameAudio,
            enableMicAudio = ui.enableMicAudio,
            enableOverlay = ui.enableOverlay
        )
        val updated = profileStore.save(profile)
        _uiState.update { it.copy(savedProfiles = updated) }
    }

    fun applyProfile(profile: SavedStreamProfile) {
        setTargetMode(profile.targetMode)
        if (profile.targetMode == StreamTargetMode.RTMP_ONLY) {
            val targetPlatform = profile.platform
            _uiState.update { current ->
                current.copy(
                    selectedPlatform = targetPlatform,
                    hasStreamKey = current.platformSaved[targetPlatform] == true,
                    selectedFps = profile.fps.coerceAtMost(60),
                    customBitrateMbps = profile.bitrateMbps.coerceIn(
                        targetPlatform.minBitrateMbps,
                        targetPlatform.maxBitrateMbps
                    ),
                    error = null
                )
            }
            viewModelScope.launch(Dispatchers.IO) {
                runCatching { streamKeyStore.saveSelectedPlatform(targetPlatform) }
                val savedUrl = runCatching { streamKeyStore.rtmpUrl(targetPlatform) }.getOrNull() ?: targetPlatform.defaultUrl
                val hasCreds = runCatching { streamKeyStore.hasCredentials(targetPlatform) }.getOrDefault(false)
                _uiState.update { current ->
                    if (current.selectedPlatform == targetPlatform) {
                        current.copy(
                            rtmpUrl = savedUrl,
                            hasStreamKey = hasCreds,
                            platformSaved = current.platformSaved + (targetPlatform to hasCreds)
                        )
                    } else {
                        current
                    }
                }
            }
        } else {
            setSelectedFps(profile.fps)
            setCustomBitrateMbps(profile.bitrateMbps)
        }
        setCaptureMode(profile.captureMode)
        setCodecChoice(profile.codecChoice)
        setThermalMode(profile.thermalMode)
        setGameAudio(profile.enableGameAudio)
        setMicAudio(profile.enableMicAudio)
        setOverlayEnabled(profile.enableOverlay)
    }

    fun deleteProfile(id: String) {
        val updated = profileStore.delete(id)
        _uiState.update { it.copy(savedProfiles = updated) }
    }

    fun saveStreamKey(rtmpUrl: String, streamKey: String): Boolean {
        val platform = _uiState.value.selectedPlatform
        return try {
            streamKeyStore.save(platform, rtmpUrl, streamKey)
            val cleanUrl = rtmpUrl.trim().trimEnd('/')
            _uiState.update { current ->
                current.copy(
                    hasStreamKey = true,
                    platformSaved = current.platformSaved + (platform to true),
                    rtmpUrl = cleanUrl,
                    error = null
                )
            }
            Log.i(TAG, "[INFO] Saved stream credentials for ${platform.id}")
            true
        } catch (e: IllegalArgumentException) {
            _uiState.update { it.copy(error = e.message) }
            false
        }
    }

    fun clearStreamKey() {
        val platform = _uiState.value.selectedPlatform
        runCatching { streamKeyStore.clear(platform) }
        _uiState.update { current ->
            current.copy(
                hasStreamKey = false,
                platformSaved = current.platformSaved + (platform to false),
                rtmpUrl = platform.defaultUrl,
                error = null
            )
        }
    }

    fun buildProjectionIntent(context: Context): Intent {
        val pm = context.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        return pm.createScreenCaptureIntent()
    }

    fun onProjectionGranted(
        resultCode: Int,
        data: Intent,
        profile: DeviceProfile,
        context: Context
    ): Boolean {
        val projection = try {
            val pm = context.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
            pm.getMediaProjection(resultCode, data)
        } catch (e: Exception) {
            Log.e(TAG, "[FAIL] getMediaProjection failed: ${e.message}", e)
            _uiState.update { it.copy(error = "Screen capture permission failed: ${e.message}") }
            return false
        }
        if (projection == null) {
            Log.e(TAG, "[FAIL] getMediaProjection returned null")
            _uiState.update { it.copy(error = "Screen capture could not be initialized. Try again.") }
            return false
        }
        return startSession(projection, profile, context)
    }

    fun reportError(message: String) {
        _uiState.update { it.copy(error = message) }
    }

    private fun startSession(
        projection: MediaProjection?,
        profile: DeviceProfile,
        context: Context
    ): Boolean {
        val ui = _uiState.value
        val preset = ui.selectedPreset ?: run {
            _uiState.update { it.copy(error = "No preset selected") }
            return false
        }

        if (ui.captureMode == CaptureMode.SCREEN && projection == null) {
            _uiState.update { it.copy(error = "Screen capture permission required") }
            return false
        }

        val destination: StreamDestination = when (ui.targetMode) {
            StreamTargetMode.PC_USB -> StreamDestination.TcpLanEndpoint(
                host = "127.0.0.1",
                port = ui.pcPort,
                isUsbTunnel = true
            )
            StreamTargetMode.PC_LAN -> {
                if (ui.pcHost.isBlank()) {
                    _uiState.update { it.copy(error = "Enter your Windows PC LAN IP address") }
                    return false
                }
                StreamDestination.TcpLanEndpoint(
                    host = ui.pcHost,
                    port = ui.pcPort,
                    isUsbTunnel = false
                )
            }
            StreamTargetMode.RTMP_ONLY -> {
                val platform = ui.selectedPlatform
                val rtmpUrl = streamKeyStore.rtmpUrl(platform) ?: run {
                    _uiState.update { it.copy(error = "Enter the ${platform.label} Stream URL first") }
                    return false
                }
                val streamKey = streamKeyStore.streamKey(platform) ?: run {
                    _uiState.update { it.copy(error = "Enter your ${platform.label} Stream Key first") }
                    return false
                }
                StreamDestination.RtmpEndpoint(url = rtmpUrl, streamKey = streamKey)
            }
        }

        val baseConfig = StreamSessionConfig.fromPreset(
            preset = preset,
            profile = profile,
            enableLocalRecording = ui.enableLocalRecording,
            localRecordingPath = if (ui.enableLocalRecording) buildRecordingPath(context) else null,
            targetMode = ui.targetMode,
            captureMode = ui.captureMode,
            enableGameAudio = ui.enableGameAudio,
            enableMicAudio = ui.enableMicAudio,
            codecChoice = ui.codecChoice,
            fpsOverride = ui.selectedFps,
            bitrateBpsOverride = ui.customBitrateMbps * 1_000_000,
            thermalMode = ui.thermalMode
        )
        // Match real phone display aspect/orientation in USB Capture Card mode (no wasted sidebars!).
        val sessionConfig = if (ui.targetMode == StreamTargetMode.PC_USB && ui.captureMode == CaptureMode.SCREEN) {
            val dm = context.resources.displayMetrics
            val (fitW, fitH) = StreamSessionConfig.fitDisplayAspect(
                baseConfig.width, baseConfig.height, dm.widthPixels, dm.heightPixels
            )
            Log.i(TAG, "[INFO] Matched phone display (${dm.widthPixels}x${dm.heightPixels}) -> ${fitW}x${fitH} @ ${baseConfig.fps}fps ${baseConfig.bitrateBps / 1000}kbps")
            baseConfig.copy(width = fitW, height = fitH)
        } else {
            baseConfig
        }

        cancelSessionJobs()
        val session = StreamSession(context, sessionConfig, destination)
        activeSession = session

        stateJob = session.state.onEach { state ->
            _uiState.update {
                it.copy(
                    streamState = state,
                    thermalWarning = when (state) {
                        is StreamState.Degraded -> state.reason
                        is StreamState.Live, is StreamState.Resumed -> null
                        else -> it.thermalWarning
                    }
                )
            }
            forwardStateToService(state, context)
            if (state is StreamState.Ended) {
                _uiState.update { it.copy(measuredBitrateKbps = 0L, rttMs = 0L, thermalWarning = null) }
                cancelSessionJobs()
                activeSession = null
                OverlayControllerService.updateTelemetry(OverlayTelemetry(isLive = false))
                runCatching { context.stopService(OverlayControllerService.stopIntent(context)) }
                runCatching { context.startService(StreamingForegroundService.stopIntent(context)) }
            }
        }.launchIn(viewModelScope)

        bitrateJob = session.measuredBitrateBps.onEach { bps ->
            _uiState.update { it.copy(measuredBitrateKbps = bps / 1000) }
        }.launchIn(viewModelScope)

        rttJob = session.rttMs.onEach { ms ->
            _uiState.update { it.copy(rttMs = ms) }
        }.launchIn(viewModelScope)

        errorJob = session.lastError.onEach { msg ->
            if (msg != null) {
                _uiState.update { it.copy(error = msg) }
            }
        }.launchIn(viewModelScope)

        micSilencedJob = session.micSilenced.onEach { silenced ->
            if (silenced) {
                _uiState.update {
                    it.copy(thermalWarning = "Microphone silenced by another app (e.g. Discord or in-game VC)")
                }
            }
            pushOverlayTelemetry()
        }.launchIn(viewModelScope)

        notifJob = viewModelScope.launch {
            var tick = 0
            while (activeSession === session) {
                kotlinx.coroutines.delay(1000L)
                val st = _uiState.value.streamState
                if (st is StreamState.Live || st is StreamState.Degraded) {
                    pushOverlayTelemetry()
                    if (++tick % 2 == 0) {
                        pushLiveNotification(context)
                    }
                }
            }
        }

        val startMs = System.currentTimeMillis()
        _uiState.update { it.copy(sessionStartMs = startMs, rttMs = 0L, measuredBitrateKbps = 0L, error = null) }
        return try {
            session.start(projection)
            if (ui.enableOverlay && android.provider.Settings.canDrawOverlays(context)) {
                pushOverlayTelemetry()
                runCatching { context.startService(OverlayControllerService.startIntent(context)) }
            }
            Log.i(TAG, "[INFO] Stream session started (mode=${ui.targetMode})")
            true
        } catch (t: Throwable) {
            Log.e(TAG, "[FAIL] Stream session failed to start: ${t.message}", t)
            cancelSessionJobs()
            activeSession = null
            runCatching { session.stop() }
            _uiState.update { it.copy(error = "Failed to start capture: ${t.message}") }
            false
        }
    }

    fun triggerInstantClip(onResult: (String) -> Unit) {
        val session = activeSession
        if (session == null) {
            onResult("No active session to clip")
            return
        }
        session.saveInstantClip { result ->
            result.onSuccess { clipFile ->
                onResult("Clip saved: ${clipFile.name}")
            }.onFailure { cause ->
                onResult("Clip failed: ${cause.message}")
            }
        }
    }

    fun stopStream(context: Context) {
        val session = activeSession
        activeSession = null
        cancelSessionJobs()
        runCatching { session?.stop() }
        _uiState.update {
            it.copy(
                streamState = StreamState.Ended(EndCause.USER_STOPPED),
                measuredBitrateKbps = 0L,
                rttMs = 0L,
                thermalWarning = null
            )
        }
        OverlayControllerService.updateTelemetry(OverlayTelemetry(isLive = false))
        runCatching { context.stopService(OverlayControllerService.stopIntent(context)) }
        runCatching { context.startService(StreamingForegroundService.stopIntent(context)) }
    }

    private fun pushOverlayTelemetry() {
        val session = activeSession ?: return
        val ui = _uiState.value
        val st = ui.streamState
        val label = when {
            session.isPaused() -> "PAUSED"
            st is StreamState.Live || st is StreamState.Resumed -> "LIVE"
            st is StreamState.Degraded -> "REDUCED"
            st is StreamState.Connecting -> "CONNECTING"
            st is StreamState.Reconnecting -> "RECONNECT"
            else -> "IDLE"
        }
        OverlayControllerService.updateTelemetry(
            OverlayTelemetry(
                isLive = st is StreamState.Live || st is StreamState.Degraded || st is StreamState.Resumed,
                statusLabel = label,
                sessionStartMs = ui.sessionStartMs,
                bitrateKbps = ui.measuredBitrateKbps,
                targetBitrateMbps = session.targetBitrateMbps(),
                isUsbOrLan = ui.targetMode != StreamTargetMode.RTMP_ONLY,
                fps = session.targetFps(),
                batteryTempC = session.readBatteryTempC(),
                micMuted = session.isMicMuted(),
                micBlocked = session.micSilenced.value,
                gameMuted = session.isGameMuted(),
                micGainPercent = session.micGainPercent(),
                gameGainPercent = session.gameGainPercent(),
                paused = session.isPaused()
            )
        )
    }

    private fun forwardStateToService(state: StreamState, context: Context) {
        when (state) {
            is StreamState.Connecting -> runCatching {
                context.startService(
                    StreamingForegroundService.updateStatusIntent(
                        context = context,
                        status = "Connecting...",
                        startMs = _uiState.value.sessionStartMs
                    )
                )
            }
            is StreamState.Live, is StreamState.Resumed -> pushLiveNotification(context)
            is StreamState.Degraded -> pushLiveNotification(context, prefix = "Reduced")
            is StreamState.Reconnecting -> runCatching {
                context.startService(
                    StreamingForegroundService.updateStatusIntent(
                        context = context,
                        status = "Reconnecting (attempt ${state.attempt})...",
                        startMs = _uiState.value.sessionStartMs
                    )
                )
            }
            is StreamState.Ended, is StreamState.Idle -> return
        }
    }

    private fun pushLiveNotification(context: Context, prefix: String? = null) {
        val session = activeSession ?: return
        val ui = _uiState.value
        val link = when (ui.targetMode) {
            StreamTargetMode.PC_USB -> "USB"
            StreamTargetMode.PC_LAN -> "Wi-Fi"
            StreamTargetMode.RTMP_ONLY -> ui.selectedPlatform.label
        }
        val res = session.liveResolution()
        val fps = session.targetFps()
        val codec = session.codecLabel()
        val micMuted = session.isMicMuted()
        val micLabel = if (micMuted) "Mic off" else "Mic on"
        val gameLabel = if (session.gameAudioEnabled()) "Game on" else "Game off"
        val rateText = if (ui.measuredBitrateKbps > 0) {
            "%.1f Mbps".format(ui.measuredBitrateKbps / 1000f)
        } else {
            "Live"
        }
        val rttText = if (ui.rttMs > 0) "${ui.rttMs} ms" else null

        val parts = mutableListOf<String>()
        if (prefix != null) parts += prefix
        parts += rateText
        if (rttText != null) parts += rttText
        parts += micLabel

        val subText = "$link · $res · ${fps}fps"
        val body = if (session.isPaused()) "Paused (video and audio muted)" else parts.joinToString(" · ")
        val detail = "$body\n$codec · $gameLabel · $micLabel"

        runCatching {
            context.startService(
                StreamingForegroundService.updateStatusIntent(
                    context = context,
                    status = body,
                    subText = subText,
                    detail = detail,
                    micMuted = micMuted,
                    startMs = ui.sessionStartMs
                )
            )
        }
    }

    private fun buildRecordingPath(context: Context): String {
        val dir = context.getExternalFilesDir("recordings") ?: context.filesDir
        dir.mkdirs()
        return "${dir.absolutePath}/livora_${System.currentTimeMillis()}.mp4"
    }

    override fun onCleared() {
        super.onCleared()
        val ctx = getApplication<Application>()
        activeSession?.stop()
        activeSession = null
        cancelSessionJobs()
        OverlayControllerService.updateTelemetry(OverlayTelemetry(isLive = false))
        runCatching { ctx.stopService(OverlayControllerService.stopIntent(ctx)) }
        runCatching { ctx.startService(StreamingForegroundService.stopIntent(ctx)) }
    }
}
