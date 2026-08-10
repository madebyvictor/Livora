package dev.livora.ui.viewmodel

import android.app.Activity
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
import dev.livora.core.reliability.StreamState
import dev.livora.core.session.StreamPreset
import dev.livora.core.session.StreamSession
import dev.livora.core.session.StreamSessionConfig
import dev.livora.data.prefs.StreamKeyStore
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.launchIn
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.update

private const val TAG = "[LivoraStreamVM]"

data class StreamUiState(
    val availablePresets: List<StreamPreset> = emptyList(),
    val selectedPreset: StreamPreset? = null,
    val hasStreamKey: Boolean = false,
    val rtmpUrl: String = "rtmp://a.rtmp.youtube.com/live2",

    // Live session stats (real values only — no mocks)
    val streamState: StreamState = StreamState.Idle,
    val uptimeSeconds: Long = 0L,
    val measuredBitrateKbps: Long = 0L,
    val thermalWarning: String? = null,

    val enableLocalRecording: Boolean = false,
    val error: String? = null
)

class StreamViewModel(application: Application) : AndroidViewModel(application) {

    private val app = application as LivoraApp
    private val streamKeyStore = StreamKeyStore(application)

    private val _uiState = MutableStateFlow(StreamUiState())
    val uiState: StateFlow<StreamUiState> = _uiState.asStateFlow()

    private var activeSession: StreamSession? = null
    private var sessionStartMs = 0L

    init {
        // Observe device profile and populate presets
        app.deviceProfileStore.profile.onEach { profile ->
            if (profile != null) {
                val presets = StreamSessionConfig.availablePresets(profile)
                _uiState.update {
                    it.copy(
                        availablePresets = presets,
                        selectedPreset = presets.firstOrNull(),
                        hasStreamKey = streamKeyStore.hasStreamKey
                    )
                }
            }
        }.launchIn(viewModelScope)
    }

    fun selectPreset(preset: StreamPreset) {
        _uiState.update { it.copy(selectedPreset = preset) }
    }

    fun setLocalRecording(enabled: Boolean) {
        _uiState.update { it.copy(enableLocalRecording = enabled) }
    }

    fun saveStreamKey(rtmpUrl: String, streamKey: String) {
        try {
            streamKeyStore.save(rtmpUrl, streamKey)
            _uiState.update { it.copy(hasStreamKey = true, rtmpUrl = rtmpUrl, error = null) }
            Log.i(TAG, "[INFO] Stream key saved")
        } catch (e: IllegalArgumentException) {
            _uiState.update { it.copy(error = e.message) }
        }
    }

    /**
     * Returns the [Intent] to request MediaProjection permission.
     * The caller (Activity) must pass the result to [onProjectionGranted].
     */
    fun buildProjectionIntent(context: Context): Intent {
        val pm = context.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        return pm.createScreenCaptureIntent()
    }

    /**
     * Called from the Activity's onActivityResult after MediaProjection permission is granted.
     */
    fun onProjectionGranted(
        resultCode: Int,
        data: Intent,
        profile: DeviceProfile,
        context: Context
    ) {
        val pm = context.getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        val projection = pm.getMediaProjection(resultCode, data)
        startSession(projection, profile, context)
    }

    private fun startSession(
        projection: MediaProjection,
        profile: DeviceProfile,
        context: Context
    ) {
        val preset = _uiState.value.selectedPreset ?: run {
            _uiState.update { it.copy(error = "No preset selected") }
            return
        }
        val rtmpUrl = streamKeyStore.rtmpUrl() ?: run {
            _uiState.update { it.copy(error = "Stream destination not configured") }
            return
        }
        val streamKey = streamKeyStore.streamKey() ?: run {
            _uiState.update { it.copy(error = "Stream key not set") }
            return
        }

        val sessionConfig = StreamSessionConfig.fromPreset(
            preset = preset,
            profile = profile,
            enableLocalRecording = _uiState.value.enableLocalRecording,
            localRecordingPath = if (_uiState.value.enableLocalRecording) {
                buildRecordingPath(context)
            } else null
        )

        val destination = StreamDestination.RtmpEndpoint(
            url = rtmpUrl,
            streamKey = streamKey
        )

        val session = StreamSession(context, sessionConfig, destination)
        activeSession = session

        // Observe state changes
        session.state.onEach { state ->
            _uiState.update { it.copy(streamState = state) }
            if (state is StreamState.Ended) {
                activeSession = null
                // Clear stream key from memory — it was used
            }
        }.launchIn(viewModelScope)

        sessionStartMs = System.currentTimeMillis()
        session.start(projection)
        Log.i(TAG, "[INFO] Stream session started")
    }

    fun stopStream() {
        activeSession?.stop()
        activeSession = null
    }

    fun clearError() {
        _uiState.update { it.copy(error = null) }
    }

    private fun buildRecordingPath(context: Context): String {
        val dir = context.getExternalFilesDir("recordings")
            ?: context.filesDir
        dir.mkdirs()
        val timestamp = System.currentTimeMillis()
        return "${dir.absolutePath}/livora_$timestamp.mp4"
    }

    override fun onCleared() {
        super.onCleared()
        activeSession?.stop()
    }
}
