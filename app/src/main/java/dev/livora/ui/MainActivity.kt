package dev.livora.ui

import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.IBinder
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
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.lifecycle.viewmodel.compose.viewModel
import dev.livora.LivoraApp
import dev.livora.core.reliability.StreamState
import dev.livora.core.service.StreamingForegroundService
import dev.livora.ui.screens.HomeScreen
import dev.livora.ui.screens.ProbeScreen
import dev.livora.ui.screens.StreamConfigScreen
import dev.livora.ui.screens.StreamingScreen
import dev.livora.ui.theme.BackgroundDeep
import dev.livora.ui.theme.LivoraTheme
import dev.livora.ui.viewmodel.MainViewModel
import dev.livora.ui.viewmodel.MainViewModelFactory
import dev.livora.ui.viewmodel.StreamViewModel

private const val REQUEST_CODE_SCREEN_CAPTURE = 1001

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

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        val app = application as LivoraApp

        setContent {
            LivoraTheme {
                val mainViewModel: MainViewModel = viewModel(
                    factory = MainViewModelFactory(app.deviceProfileStore)
                )
                val streamViewModel: StreamViewModel = viewModel()
                val mainUiState by mainViewModel.uiState.collectAsState()
                val streamUiState by streamViewModel.uiState.collectAsState()

                var showConfig by remember { mutableStateOf(false) }
                var showStreaming by remember { mutableStateOf(false) }
                var sessionStartMs by remember { mutableStateOf(0L) }

                // MediaProjection permission launcher
                val projectionLauncher = rememberLauncherForActivityResult(
                    ActivityResultContracts.StartActivityForResult()
                ) { result ->
                    if (result.resultCode == Activity.RESULT_OK && result.data != null) {
                        val profile = mainUiState.deviceProfile ?: return@rememberLauncherForActivityResult
                        // Start foreground service before obtaining projection
                        startForegroundService(StreamingForegroundService.startIntent(this))
                        streamViewModel.onProjectionGranted(
                            resultCode = result.resultCode,
                            data = result.data!!,
                            profile = profile,
                            context = this
                        )
                        sessionStartMs = System.currentTimeMillis()
                        showConfig = false
                        showStreaming = true
                    }
                }

                Scaffold { innerPadding ->
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .background(BackgroundDeep)
                            .padding(innerPadding)
                    ) {
                        when {
                            // Session is active — show streaming screen
                            showStreaming -> {
                                StreamingScreen(
                                    streamState = streamUiState.streamState,
                                    sessionStartMs = sessionStartMs,
                                    measuredBitrateKbps = streamUiState.measuredBitrateKbps,
                                    thermalWarning = streamUiState.thermalWarning,
                                    onStop = {
                                        streamViewModel.stopStream()
                                        startService(StreamingForegroundService.stopIntent(this@MainActivity))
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
                                    hasStreamKey = streamUiState.hasStreamKey,
                                    enableLocalRecording = streamUiState.enableLocalRecording,
                                    onPresetSelected = streamViewModel::selectPreset,
                                    onStreamKeySubmit = streamViewModel::saveStreamKey,
                                    onLocalRecordingToggle = streamViewModel::setLocalRecording,
                                    onGoLive = {
                                        // Request MediaProjection permission, then start
                                        val intent = streamViewModel.buildProjectionIntent(this@MainActivity)
                                        projectionLauncher.launch(intent)
                                    },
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
                                    onGoLive = { showConfig = true }
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
