package dev.livora.core.pipeline

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.Process
import android.util.Log
import androidx.core.content.ContextCompat
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "[LivoraMicAudio]"
private const val MIC_SAMPLE_RATE = 48_000
private const val MIC_ENCODING = AudioFormat.ENCODING_PCM_16BIT
private const val TARGET_CHUNK_FRAMES = 1024 // 21.33ms @ 48kHz (exact 1:1 match to 1 AAC-LC frame)

/**
 * Captures microphone audio as an independent 48 kHz PCM-16LE track.
 *
 * - Runs on a dedicated `THREAD_PRIORITY_AUDIO` (-16) thread with a generous kernel buffer.
 * - Uses `MIC` / `CAMCORDER` so Android never forces VoIP/call-mode DSP or BT HFP mono.
 * - Monitors `AudioRecordingCallback.isClientSilenced` on Android 10+ so Livora notifies
 *   the streamer immediately if Discord or an in-game VC steals the microphone.
 */
class MicAudioCapture(
    private val context: Context,
    private val listener: DualAudioTrackListener,
    private val onSilencedChanged: ((Boolean) -> Unit)? = null,
    private val onCaptureStopped: (() -> Unit)? = null
) {

    @Volatile private var audioRecord: AudioRecord? = null
    private var captureThread: Thread? = null
    private val running = AtomicBoolean(false)
    private val silenced = AtomicBoolean(false)
    private var recordingCallback: AudioManager.AudioRecordingCallback? = null
    private val mainHandler = Handler(Looper.getMainLooper())

    val sampleRate: Int get() = MIC_SAMPLE_RATE
    var channelCount: Int = 1
        private set

    fun isSilencedBySystem(): Boolean = silenced.get()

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
            val bufSize = maxOf(minBuf * 2, chunkBytes * 8)
            for (source in sources) {
                val candidate = try {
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
        silenced.set(false)
        registerSilencedCallback(initialized)

        try {
            initialized.startRecording()
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] Mic startRecording failed (background/contention): ${e.message}")
            unregisterSilencedCallback(initialized)
            runCatching { initialized.release() }
            audioRecord = null
            listener.onTrackError(AudioTrackId.MIC, e)
            return false
        }
        running.set(true)
        Log.i(TAG, "[INFO] Mic capture started (${MIC_SAMPLE_RATE}Hz, ${chosenChannels}ch, chunkBytes=$chosenChunkBytes)")

        val thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            val bytesPerFrame = chosenChannels * 2
            val readBuf = ByteArray(chosenChunkBytes)
            var totalFrames = 0L
            try {
                while (running.get()) {
                    val read = try {
                        val rec = audioRecord ?: break
                        rec.read(readBuf, 0, readBuf.size, AudioRecord.READ_BLOCKING)
                    } catch (e: Exception) {
                        if (running.get()) Log.w(TAG, "[WARN] Mic AudioRecord read error: ${e.message}")
                        break
                    }
                    if (read > 0) {
                        val aligned = read - (read % bytesPerFrame)
                        if (aligned > 0) {
                            val ptsUs = (totalFrames * 1_000_000L) / MIC_SAMPLE_RATE
                            totalFrames += (aligned / bytesPerFrame)
                            listener.onTrackPcmFrame(
                                trackId = AudioTrackId.MIC,
                                pcmData = readBuf.copyOf(aligned),
                                sampleRate = MIC_SAMPLE_RATE,
                                channels = chosenChannels,
                                ptsUs = ptsUs
                            )
                        }
                    } else if (read == AudioRecord.ERROR_INVALID_OPERATION || read == AudioRecord.ERROR_DEAD_OBJECT) {
                        Log.w(TAG, "[WARN] Mic AudioRecord stopped with code $read")
                        break
                    }
                }
            } finally {
                if (running.get()) {
                    running.set(false)
                    onCaptureStopped?.invoke()
                }
            }
        }, "livora-mic-audio").apply {
            isDaemon = true
            start()
        }
        captureThread = thread
        return true
    }

    private fun registerSilencedCallback(recorder: AudioRecord) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val cb = object : AudioManager.AudioRecordingCallback() {
            override fun onRecordingConfigChanged(configs: MutableList<android.media.AudioRecordingConfiguration>?) {
                val mine = configs?.firstOrNull { it.clientAudioSessionId == recorder.audioSessionId }
                val isNowSilenced = mine?.isClientSilenced == true
                if (silenced.getAndSet(isNowSilenced) != isNowSilenced) {
                    Log.w(TAG, "[WARN] Mic silenced state changed -> $isNowSilenced")
                    onSilencedChanged?.invoke(isNowSilenced)
                }
            }
        }
        recordingCallback = cb
        runCatching { recorder.registerAudioRecordingCallback({ mainHandler.post(it) }, cb) }
    }

    private fun unregisterSilencedCallback(recorder: AudioRecord?) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val cb = recordingCallback ?: return
        recordingCallback = null
        runCatching { recorder?.unregisterAudioRecordingCallback(cb) }
    }

    fun stop() {
        running.set(false)
        val rec = audioRecord
        unregisterSilencedCallback(rec)
        runCatching { rec?.stop() }
        runCatching { captureThread?.join(500) }
        captureThread = null
        runCatching { rec?.release() }
        audioRecord = null
        silenced.set(false)
        Log.i(TAG, "[INFO] Mic capture stopped")
    }
}
