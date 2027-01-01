package dev.livora.core.pipeline

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.util.Log
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

private const val TAG = "[LivoraMicAudio]"
private const val MIC_SAMPLE_RATE = 48_000
private const val MIC_ENCODING = AudioFormat.ENCODING_PCM_16BIT
private const val TARGET_CHUNK_FRAMES = 480 // 10ms @ 48kHz

/**
 * Captures microphone audio as an independent 48 kHz PCM-16LE track.
 *
 * Attempts stereo first and falls back to mono when hardware only supports mono mic,
 * reporting the real [channelCount] via [DualAudioTrackListener].
 */
class MicAudioCapture(
    private val context: Context,
    private val listener: DualAudioTrackListener
) {

    private var audioRecord: AudioRecord? = null
    private val scope = CoroutineScope(Dispatchers.IO + SupervisorJob())
    private var captureJob: Job? = null

    val sampleRate: Int get() = MIC_SAMPLE_RATE
    var channelCount: Int = 1
        private set

    fun hasPermission(): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED

    @SuppressLint("MissingPermission")
    fun start(): Boolean {
        if (!hasPermission()) {
            val err = SecurityException("RECORD_AUDIO permission not granted")
            Log.w(TAG, "[WARN] ${err.message}")
            listener.onTrackError(AudioTrackId.MIC, err)
            return false
        }

        val candidates = listOf(
            AudioFormat.CHANNEL_IN_STEREO to 2,
            AudioFormat.CHANNEL_IN_MONO to 1
        )

        var initialized: AudioRecord? = null
        var chosenChannels = 1
        var chosenChunkBytes = TARGET_CHUNK_FRAMES * 2

        val sources = intArrayOf(
            MediaRecorder.AudioSource.MIC,
            MediaRecorder.AudioSource.CAMCORDER
        )
        for ((channelMask, chCount) in candidates) {
            val minBuf = AudioRecord.getMinBufferSize(MIC_SAMPLE_RATE, channelMask, MIC_ENCODING)
            if (minBuf <= 0) continue
            val chunkBytes = TARGET_CHUNK_FRAMES * chCount * 2
            val bufSize = minBuf.coerceAtLeast(chunkBytes * 2)
            for (source in sources) {
                val candidate = try {
                    // Use MIC/CAMCORDER instead of VOICE_COMMUNICATION so Android never forces
                    // VoIP/call-mode DSP or Bluetooth HFP/SCO mono routing.
                    AudioRecord(
                        source,
                        MIC_SAMPLE_RATE,
                        channelMask,
                        MIC_ENCODING,
                        bufSize
                    )
                } catch (e: Exception) {
                    Log.w(TAG, "[WARN] Mic init failed for ${chCount}ch source=$source: ${e.message}")
                    null
                }
                if (candidate != null && candidate.state == AudioRecord.STATE_INITIALIZED) {
                    initialized = candidate
                    chosenChannels = chCount
                    chosenChunkBytes = chunkBytes
                    break
                } else {
                    runCatching { candidate?.release() }
                }
            }
            if (initialized != null) break
        }

        if (initialized == null) {
            val err = IllegalStateException("Mic AudioRecord failed to initialize")
            Log.e(TAG, "[FAIL] ${err.message}")
            listener.onTrackError(AudioTrackId.MIC, err)
            return false
        }

        channelCount = chosenChannels
        audioRecord = initialized
        try {
            initialized.startRecording()
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] Mic startRecording failed (background/contention): ${e.message}")
            runCatching { initialized.release() }
            audioRecord = null
            listener.onTrackError(AudioTrackId.MIC, e)
            return false
        }
        Log.i(TAG, "[INFO] Mic capture started (${MIC_SAMPLE_RATE}Hz, ${chosenChannels}ch, chunkBytes=$chosenChunkBytes)")

        captureJob = scope.launch {
            val bytesPerFrame = chosenChannels * 2
            val readBuf = ByteArray(chosenChunkBytes)
            var totalFrames = 0L
            while (isActive) {
                val read = try {
                    audioRecord?.read(readBuf, 0, readBuf.size) ?: break
                } catch (e: Exception) {
                    Log.w(TAG, "[WARN] Mic AudioRecord read error: ${e.message}")
                    break
                }
                if (read > 0) {
                    val ptsUs = (totalFrames * 1_000_000L) / MIC_SAMPLE_RATE
                    totalFrames += (read / bytesPerFrame)
                    listener.onTrackPcmFrame(
                        trackId = AudioTrackId.MIC,
                        pcmData = readBuf.copyOf(read),
                        sampleRate = MIC_SAMPLE_RATE,
                        channels = chosenChannels,
                        ptsUs = ptsUs
                    )
                } else if (read == AudioRecord.ERROR_INVALID_OPERATION || read == AudioRecord.ERROR_DEAD_OBJECT) {
                    Log.w(TAG, "[WARN] Mic AudioRecord stopped with code $read")
                    break
                }
            }
        }
        return true
    }

    fun stop() {
        captureJob?.cancel()
        captureJob = null
        runCatching { audioRecord?.stop() }
        runCatching { audioRecord?.release() }
        audioRecord = null
        Log.i(TAG, "[INFO] Mic capture stopped")
    }
}
