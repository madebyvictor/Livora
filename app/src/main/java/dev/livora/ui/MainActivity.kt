package dev.livora.ui

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.core.content.ContextCompat
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import dev.livora.LivoraApp
import dev.livora.core.service.StreamingForegroundService
import dev.livora.ui.screens.HomeScreen
import dev.livora.ui.screens.ProbeScreen
import dev.livora.ui.screens.StreamConfigScreen
import dev.livora.ui.screens.StreamingScreen
import dev.livora.ui.screens.TouchDeckScreen
import dev.livora.ui.screens.UserGuideScreen
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.LivoraTheme
import dev.livora.ui.viewmodel.MainViewModel
import dev.livora.ui.viewmodel.MainViewModelFactory
import dev.livora.ui.viewmodel.StreamViewModel

/**
 * Single activity. Hosts all screens via state-driven Compose navigation.
 *
 * Screen routing:
 *   ProbeScreen  <-- Phase 0 still running / failed
 *   HomeScreen   <-- probe complete, no active session
 *   StreamConfigScreen <-- user pressed Go Live
 *   StreamingScreen    <-- session active
 */
class MainActivity : ComponentActivity() {

    companion object {
        const val ACTION_USB_CAPTURE = "dev.livora.ACTION_USB_CAPTURE"
        const val ACTION_OPEN_SETUP = "dev.livora.ACTION_OPEN_SETUP"
        const val EXTRA_PORT = "livora_port"
        const val EXTRA_AUTO_USB = "livora_auto_usb"
        const val DEFAULT_PORT = 19870
    }

    private var pendingUsbAutoLaunch by mutableStateOf<Int?>(null)
    private var pendingOpenSetup by mutableStateOf(false)
    private var pendingSharedText by mutableStateOf<String?>(null)

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        captureExternalIntents(intent)
    }

    private fun captureExternalIntents(intent: Intent?) {
        when (intent?.action) {
            ACTION_USB_CAPTURE -> pendingUsbAutoLaunch = intent.getIntExtra(EXTRA_PORT, DEFAULT_PORT)
            ACTION_OPEN_SETUP -> pendingOpenSetup = true
            Intent.ACTION_SEND -> {
                val shared = intent.getStringExtra(Intent.EXTRA_TEXT)
                if (!shared.isNullOrBlank()) {
                    pendingSharedText = shared
                }
            }
            else -> {
                if (intent?.getBooleanExtra(EXTRA_AUTO_USB, false) == true) {
                    pendingUsbAutoLaunch = intent.getIntExtra(EXTRA_PORT, DEFAULT_PORT)
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        captureExternalIntents(intent)

        val app = application as LivoraApp

        setContent {
            LivoraTheme {
                val mainViewModel: MainViewModel = viewModel(
                    factory = MainViewModelFactory(app.deviceProfileStore, app.probeError)
                )
                val streamViewModel: StreamViewModel = viewModel()
                val mainUiState by mainViewModel.uiState.collectAsState()
                val streamUiState by streamViewModel.uiState.collectAsState()

                val coroutineScope = rememberCoroutineScope()
                var showConfig by rememberSaveable { mutableStateOf(false) }
                var showStreaming by rememberSaveable { mutableStateOf(false) }
                var showGuide by rememberSaveable { mutableStateOf(false) }
                var showTouchDeck by rememberSaveable { mutableStateOf(false) }

                val permissionLauncher = rememberLauncherForActivityResult(
                    ActivityResultContracts.RequestMultiplePermissions()
                ) { /* User choice honored; audio/camera capture checks grants dynamically. */ }

                LaunchedEffect(Unit) {
                    val missing = mutableListOf<String>()
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                        ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                    ) {
                        missing += Manifest.permission.POST_NOTIFICATIONS
                    }
                    if (ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                        missing += Manifest.permission.RECORD_AUDIO
                    }
                    if (missing.isNotEmpty()) {
                        permissionLauncher.launch(missing.toTypedArray())
                    }
                }

                // MediaProjection permission launcher (awaits FGS startForeground for Android 14/15!)
                val projectionLauncher = rememberLauncherForActivityResult(
                    ActivityResultContracts.StartActivityForResult()
                ) { result ->
                    if (result.resultCode == Activity.RESULT_OK && result.data != null) {
                        val profile = mainUiState.deviceProfile ?: run {
                            runCatching { startService(StreamingForegroundService.stopIntent(this@MainActivity)) }
                            return@rememberLauncherForActivityResult
                        }
                        val dataIntent = result.data!!
                        startForegroundService(StreamingForegroundService.startIntent(this))
                        coroutineScope.launch {
                            val ready = withTimeoutOrNull(3000L) {
                                StreamingForegroundService.isForegroundReady.first { it }
                            } ?: false
                            if (!ready) {
                                streamViewModel.reportError("Foreground service failed to start for screen capture")
                                return@launch
                            }
                            val started = streamViewModel.onProjectionGranted(
                                resultCode = result.resultCode,
                                data = dataIntent,
                                profile = profile,
                                context = this@MainActivity
                            )
                            if (started) {
                                showConfig = false
                                showStreaming = true
                            } else {
                                startService(StreamingForegroundService.stopIntent(this@MainActivity))
                            }
                        }
                    } else {
                        // User cancelled the capture dialog — stop any mic pre-warm service.
                        runCatching {
                            startService(StreamingForegroundService.stopIntent(this@MainActivity))
                        }
                    }
                }

                // Auto plug-and-play: PC launched us via `adb shell am start -a dev.livora.ACTION_USB_CAPTURE`.
                val autoPort = pendingUsbAutoLaunch
                val readyProfile = mainUiState.deviceProfile
                LaunchedEffect(autoPort, readyProfile, showStreaming) {
                    if (autoPort != null && readyProfile != null) {
                        pendingUsbAutoLaunch = null
                        if (!showStreaming) {
                            streamViewModel.prepareUsbAutoLaunch(autoPort, readyProfile)
                            val hasMic = ContextCompat.checkSelfPermission(
                                this@MainActivity,
                                Manifest.permission.RECORD_AUDIO
                            ) == PackageManager.PERMISSION_GRANTED
                            if (hasMic) {
                                runCatching {
                                    startForegroundService(StreamingForegroundService.prewarmMicIntent(this@MainActivity))
                                }
                            }
                            val captureIntent = streamViewModel.buildProjectionIntent(this@MainActivity)
                            projectionLauncher.launch(captureIntent)
                        }
                    }
                }

                // Quick Settings tile -> jump straight to Setup
                LaunchedEffect(pendingOpenSetup, mainUiState.deviceProfile) {
                    if (pendingOpenSetup && mainUiState.deviceProfile != null) {
                        pendingOpenSetup = false
                        showGuide = false
                        if (!showStreaming) showConfig = true
                    }
                }

                // Android Share sheet -> extract YouTube Live video ID for Chat Overlay
                LaunchedEffect(pendingSharedText) {
                    val shared = pendingSharedText ?: return@LaunchedEffect
                    pendingSharedText = null
                    val id = streamViewModel.handleSharedLink(shared)
                    val msg = if (id != null) {
                        "YouTube chat linked: $id"
                    } else {
                        "No YouTube video ID found in shared link"
                    }
                    android.widget.Toast.makeText(this@MainActivity, msg, android.widget.Toast.LENGTH_SHORT).show()
                }

                Scaffold { innerPadding ->
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .background(BackgroundDeep)
                            .padding(innerPadding)
                    ) {
                        when {
                            // Built-in offline User Guide
                            showGuide -> {
                                UserGuideScreen(onBack = { showGuide = false })
                            }

                            // PC Touch Deck (v0.2.0 livora-ipc client)
                            showTouchDeck -> {
                                TouchDeckScreen(onBack = { showTouchDeck = false })
                            }

                            // Session is active — show streaming screen
                            showStreaming -> {
                                StreamingScreen(
                                    streamState = streamUiState.streamState,
                                    sessionStartMs = streamUiState.sessionStartMs,
                                    measuredBitrateKbps = streamUiState.measuredBitrateKbps,
                                    rttMs = streamUiState.rttMs,
                                    thermalWarning = streamUiState.thermalWarning,
                                    lastError = streamUiState.error,
                                    onStop = {
                                        streamViewModel.stopStream(this@MainActivity)
                                    },
                                    onClipCapture = {
                                        streamViewModel.triggerInstantClip { msg ->
                                            runOnUiThread {
                                                android.widget.Toast.makeText(this@MainActivity, msg, android.widget.Toast.LENGTH_LONG).show()
                                            }
                                        }
                                    },
                                    onDismiss = {
                                        showStreaming = false
                                        showConfig = false
                                    }
                                )
                            }

                            // Config screen
                            showConfig && mainUiState.deviceProfile != null -> {
                                StreamConfigScreen(
                                    presets = streamUiState.availablePresets,
                                    selectedPreset = streamUiState.selectedPreset,
                                    targetMode = streamUiState.targetMode,
                                    captureMode = streamUiState.captureMode,
                                    pcHost = streamUiState.pcHost,
                                    pcPort = streamUiState.pcPort,
                                    enableGameAudio = streamUiState.enableGameAudio,
                                    enableMicAudio = streamUiState.enableMicAudio,
                                    hasStreamKey = streamUiState.hasStreamKey,
                                    selectedPlatform = streamUiState.selectedPlatform,
                                    platformSaved = streamUiState.platformSaved,
                                    savedRtmpUrl = streamUiState.rtmpUrl,
                                    enableLocalRecording = streamUiState.enableLocalRecording,
                                    enableOverlay = streamUiState.enableOverlay,
                                    chatConfig = streamUiState.chatConfig,
                                    savedProfiles = streamUiState.savedProfiles,
                                    codecChoice = streamUiState.codecChoice,
                                    hevcSupported = streamUiState.hevcSupported,
                                    selectedFps = streamUiState.selectedFps,
                                    maxDisplayFps = streamUiState.maxDisplayFps,
                                    customBitrateMbps = streamUiState.customBitrateMbps,
                                    thermalMode = streamUiState.thermalMode,
                                    onPresetSelected = streamViewModel::selectPreset,
                                    onPlatformSelected = streamViewModel::selectPlatform,
                                    onCodecSelected = streamViewModel::setCodecChoice,
                                    onFpsSelected = streamViewModel::setSelectedFps,
                                    onBitrateMbpsChanged = streamViewModel::setCustomBitrateMbps,
                                    onThermalModeSelected = streamViewModel::setThermalMode,
                                    onTargetModeSelected = streamViewModel::setTargetMode,
                                    onCaptureModeSelected = streamViewModel::setCaptureMode,
                                    onPcEndpointChanged = streamViewModel::setPcEndpoint,
                                    onGameAudioToggle = streamViewModel::setGameAudio,
                                    onMicAudioToggle = streamViewModel::setMicAudio,
                                    onStreamKeySubmit = streamViewModel::saveStreamKey,
                                    onStreamKeyClear = streamViewModel::clearStreamKey,
                                    onLocalRecordingToggle = streamViewModel::setLocalRecording,
                                    onOverlayToggle = streamViewModel::setOverlayEnabled,
                                    onChatConfigChanged = streamViewModel::updateChatConfig,
                                    onSaveProfile = streamViewModel::saveCurrentProfile,
                                    onApplyProfile = streamViewModel::applyProfile,
                                    onDeleteProfile = streamViewModel::deleteProfile,
                                    onGoLive = {
                                        val profile = mainUiState.deviceProfile ?: return@StreamConfigScreen
                                        if (streamUiState.captureMode == dev.livora.core.session.CaptureMode.CAMERA) {
                                            if (ContextCompat.checkSelfPermission(this@MainActivity, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
                                                permissionLauncher.launch(arrayOf(Manifest.permission.CAMERA))
                                                return@StreamConfigScreen
                                            }
                                            startForegroundService(StreamingForegroundService.startIntent(this@MainActivity, isCameraMode = true))
                                            coroutineScope.launch {
                                                val ready = withTimeoutOrNull(3000L) {
                                                    StreamingForegroundService.isForegroundReady.first { it }
                                                } ?: false
                                                if (!ready) {
                                                    streamViewModel.reportError("Foreground service failed to start for camera capture")
                                                    runCatching { startService(StreamingForegroundService.stopIntent(this@MainActivity)) }
                                                    return@launch
                                                }
                                                val started = streamViewModel.startCameraSession(profile, this@MainActivity)
                                                if (started) {
                                                    showConfig = false
                                                    showStreaming = true
                                                } else {
                                                    runCatching { startService(StreamingForegroundService.stopIntent(this@MainActivity)) }
                                                }
                                            }
                                        } else {
                                            val hasMic = ContextCompat.checkSelfPermission(
                                                this@MainActivity,
                                                Manifest.permission.RECORD_AUDIO
                                            ) == PackageManager.PERMISSION_GRANTED
                                            if (hasMic && streamUiState.enableMicAudio) {
                                                runCatching {
                                                    startForegroundService(StreamingForegroundService.prewarmMicIntent(this@MainActivity))
                                                }
                                            }
                                            val intent = streamViewModel.buildProjectionIntent(this@MainActivity)
                                            projectionLauncher.launch(intent)
                                        }
                                    },
                                    onOpenGuide = { showGuide = true },
                                    onBack = { showConfig = false },
                                    error = streamUiState.error
                                )
                            }

                            // Probe still running or failed
                            mainUiState.isProbeRunning || mainUiState.probeError != null -> {
                                ProbeScreen(error = mainUiState.probeError)
                            }

                            // Home
                            mainUiState.deviceProfile != null -> {
                                HomeScreen(
                                    deviceProfile = mainUiState.deviceProfile!!,
                                    targetMode = streamUiState.targetMode,
                                    selectedPlatform = streamUiState.selectedPlatform,
                                    platformSaved = streamUiState.platformSaved,
                                    chatConfig = streamUiState.chatConfig,
                                    savedProfiles = streamUiState.savedProfiles,
                                    onGoLive = { showConfig = true },
                                    onQuickSelectPlatform = { platform ->
                                        streamViewModel.setTargetMode(dev.livora.core.session.StreamTargetMode.RTMP_ONLY)
                                        streamViewModel.selectPlatform(platform)
                                        showConfig = true
                                    },
                                    onQuickSelectUsb = {
                                        if (streamUiState.targetMode == dev.livora.core.session.StreamTargetMode.RTMP_ONLY) {
                                            streamViewModel.setTargetMode(dev.livora.core.session.StreamTargetMode.PC_USB)
                                        }
                                        showConfig = true
                                    },
                                    onApplyProfile = { profile ->
                                        streamViewModel.applyProfile(profile)
                                        showConfig = true
                                    },
                                    onRequestMicPermission = {
                                        permissionLauncher.launch(arrayOf(Manifest.permission.RECORD_AUDIO))
                                    },
                                    onOpenGuide = { showGuide = true },
                                    onOpenTouchDeck = { showTouchDeck = true }
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
