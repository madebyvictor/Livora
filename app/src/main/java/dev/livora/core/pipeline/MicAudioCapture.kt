package dev.livora.core.pipeline

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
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
 * Runs on a dedicated `THREAD_PRIORITY_AUDIO` (-16) thread with a generous kernel buffer
 * so games never starve the mic capture loop. Attempts stereo first and falls back to mono
 * when hardware only supports a mono mic.
 */
class MicAudioCapture(
    private val context: Context,
    private val listener: DualAudioTrackListener
) {

    private var audioRecord: AudioRecord? = null
    private var captureThread: Thread? = null
    private val running = AtomicBoolean(false)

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
            val bufSize = maxOf(minBuf * 2, chunkBytes * 8)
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
        running.set(true)
        Log.i(TAG, "[INFO] Mic capture started (${MIC_SAMPLE_RATE}Hz, ${chosenChannels}ch, chunkBytes=$chosenChunkBytes)")

        val thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            val bytesPerFrame = chosenChannels * 2
            val readBuf = ByteArray(chosenChunkBytes)
            var totalFrames = 0L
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
        }, "livora-mic-audio").apply {
            isDaemon = true
            start()
        }
        captureThread = thread
        return true
    }

    fun stop() {
        running.set(false)
        runCatching { audioRecord?.stop() }
        runCatching { captureThread?.join(300) }
        captureThread = null
        runCatching { audioRecord?.release() }
        audioRecord = null
        Log.i(TAG, "[INFO] Mic capture stopped")
    }
}
