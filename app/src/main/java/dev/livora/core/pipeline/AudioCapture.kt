package dev.livora.core.pipeline

import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Log
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

private const val TAG = "[LivoraAudio]"

private const val SAMPLE_RATE = 44100
private const val CHANNEL_CONFIG = AudioFormat.CHANNEL_IN_STEREO
private const val AUDIO_FORMAT = AudioFormat.ENCODING_PCM_16BIT

/**
 * Captures audio from the device microphone via [AudioRecord] and delivers
 * raw PCM frames to [AudioOutputListener].
 *
 * Phase 3 extension: [MediaRecorder.AudioSource.REMOTE_SUBMIX] can be used
 * for game audio capture (requires API 29+ AudioPlaybackCaptureConfiguration
 * with USAGE_GAME).
 *
 * Note: RECORD_AUDIO permission must be granted before calling [start].
 */
class AudioCapture(private val listener: AudioOutputListener) {

    private var audioRecord: AudioRecord? = null
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private var captureJob: Job? = null
    private val bufferSize: Int

    init {
        bufferSize = AudioRecord.getMinBufferSize(SAMPLE_RATE, CHANNEL_CONFIG, AUDIO_FORMAT)
            .coerceAtLeast(8192) // floor to avoid tiny buffers on some Mediatek devices
    }

    val sampleRate: Int get() = SAMPLE_RATE
    val channelCount: Int get() = 2

    /**
     * Start capturing. Delivers PCM frames to [listener] continuously until [stop].
     */
    fun start() {
        audioRecord = AudioRecord(
            MediaRecorder.AudioSource.MIC,
            SAMPLE_RATE,
            CHANNEL_CONFIG,
            AUDIO_FORMAT,
            bufferSize
        ).also { recorder ->
            if (recorder.state != AudioRecord.STATE_INITIALIZED) {
                Log.e(TAG, "[FAIL] AudioRecord failed to initialize")
                listener.onAudioError(RuntimeException("AudioRecord init failed"))
                return
            }
            recorder.startRecording()
            Log.i(TAG, "[INFO] Audio capture started (${SAMPLE_RATE}Hz, bufSize=$bufferSize)")
        }

        captureJob = scope.launch {
            val buffer = ByteArray(bufferSize)
            while (isActive) {
                val read = audioRecord?.read(buffer, 0, buffer.size) ?: break
                if (read > 0) {
                    listener.onAudioFrame(buffer.copyOf(read))
                } else if (read == AudioRecord.ERROR_INVALID_OPERATION) {
                    Log.w(TAG, "[WARN] AudioRecord invalid operation")
                    break
                }
            }
        }
    }

    fun stop() {
        captureJob?.cancel()
        captureJob = null
        audioRecord?.stop()
        audioRecord?.release()
        audioRecord = null
        Log.i(TAG, "[INFO] Audio capture stopped")
    }
}

interface AudioOutputListener {
    /** Delivers raw PCM audio bytes. Encoding happens in [AudioEncoder] (Phase 3). */
    fun onAudioFrame(pcmData: ByteArray)
    fun onAudioError(cause: Throwable)
}
