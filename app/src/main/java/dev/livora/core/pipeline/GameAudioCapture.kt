package dev.livora.core.pipeline

import android.annotation.SuppressLint
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.os.Build
import android.os.Process
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "[LivoraGameAudio]"
private const val GAME_SAMPLE_RATE = 48_000
private const val GAME_CHANNELS = 2
private const val GAME_CHANNEL_MASK = AudioFormat.CHANNEL_IN_STEREO
private const val GAME_ENCODING = AudioFormat.ENCODING_PCM_16BIT
private const val BYTES_PER_FRAME = GAME_CHANNELS * 2 // 16-bit stereo
private const val TARGET_CHUNK_FRAMES = 1024 // 21.33ms @ 48kHz (exact 1:1 match to 1 AAC-LC frame)

enum class GameAudioStatus {
    IDLE,
    ACTIVE,
    UNSUPPORTED_API,
    ERROR
}

interface DualAudioTrackListener {
    fun onTrackPcmFrame(
        trackId: AudioTrackId,
        pcmData: ByteArray,
        sampleRate: Int,
        channels: Int,
        ptsUs: Long
    )
    fun onTrackError(trackId: AudioTrackId, cause: Throwable)
}

/**
 * Captures internal device/game audio via Android 10+ (API 29+)
 * [AudioPlaybackCaptureConfiguration] bound to an active [MediaProjection].
 *
 * Runs on a dedicated `THREAD_PRIORITY_AUDIO` (-16) thread with a generous ring buffer
 * so CPU spikes in heavy games (BGMI/CODM) never cause rhythmic audio cuts or underruns.
 */
class GameAudioCapture(private val listener: DualAudioTrackListener) {

    @Volatile private var audioRecord: AudioRecord? = null
    private var captureThread: Thread? = null
    private val running = AtomicBoolean(false)

    var status: GameAudioStatus = GameAudioStatus.IDLE
        private set

    val sampleRate: Int get() = GAME_SAMPLE_RATE
    val channelCount: Int get() = GAME_CHANNELS

    @SuppressLint("MissingPermission")
    fun start(projection: MediaProjection): GameAudioStatus {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            Log.w(TAG, "[WARN] AudioPlaybackCapture requires Android 10 (API 29+); game audio disabled")
            status = GameAudioStatus.UNSUPPORTED_API
            return status
        }

        val minBuf = AudioRecord.getMinBufferSize(GAME_SAMPLE_RATE, GAME_CHANNEL_MASK, GAME_ENCODING)
        if (minBuf <= 0) {
            val err = IllegalStateException("Unsupported game audio format (minBuf=$minBuf)")
            Log.e(TAG, "[FAIL] ${err.message}")
            listener.onTrackError(AudioTrackId.GAME, err)
            status = GameAudioStatus.ERROR
            return status
        }

        val chunkBytes = TARGET_CHUNK_FRAMES * BYTES_PER_FRAME
        // Generous kernel buffer (~170ms+) prevents rhythmic underruns during heavy gameplay.
        val bufferSize = maxOf(minBuf * 2, chunkBytes * 8)

        return try {
            val config = AudioPlaybackCaptureConfiguration.Builder(projection)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()

            val format = AudioFormat.Builder()
                .setEncoding(GAME_ENCODING)
                .setSampleRate(GAME_SAMPLE_RATE)
                .setChannelMask(GAME_CHANNEL_MASK)
                .build()

            val recorder = AudioRecord.Builder()
                .setAudioFormat(format)
                .setBufferSizeInBytes(bufferSize)
                .setAudioPlaybackCaptureConfig(config)
                .build()

            if (recorder.state != AudioRecord.STATE_INITIALIZED) {
                recorder.release()
                val err = IllegalStateException("Game AudioRecord failed to initialize")
                Log.e(TAG, "[FAIL] ${err.message}")
                listener.onTrackError(AudioTrackId.GAME, err)
                status = GameAudioStatus.ERROR
                return status
            }

            audioRecord = recorder
            recorder.startRecording()
            running.set(true)
            status = GameAudioStatus.ACTIVE
            Log.i(TAG, "[INFO] Game audio capture started (${GAME_SAMPLE_RATE}Hz, ${GAME_CHANNELS}ch, bufSize=$bufferSize, chunk=$TARGET_CHUNK_FRAMES)")

            val thread = Thread({
                Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
                val readBuf = ByteArray(chunkBytes)
                var totalFrames = 0L
                while (running.get()) {
                    val read = try {
                        val rec = audioRecord ?: break
                        rec.read(readBuf, 0, readBuf.size, AudioRecord.READ_BLOCKING)
                    } catch (e: Exception) {
                        if (running.get()) Log.w(TAG, "[WARN] Game AudioRecord read error: ${e.message}")
                        break
                    }
                    if (read > 0) {
                        val aligned = read - (read % BYTES_PER_FRAME)
                        if (aligned > 0) {
                            val ptsUs = (totalFrames * 1_000_000L) / GAME_SAMPLE_RATE
                            totalFrames += (aligned / BYTES_PER_FRAME)
                            listener.onTrackPcmFrame(
                                trackId = AudioTrackId.GAME,
                                pcmData = readBuf.copyOf(aligned),
                                sampleRate = GAME_SAMPLE_RATE,
                                channels = GAME_CHANNELS,
                                ptsUs = ptsUs
                            )
                        }
                    } else if (read == AudioRecord.ERROR_INVALID_OPERATION || read == AudioRecord.ERROR_DEAD_OBJECT) {
                        Log.w(TAG, "[WARN] Game AudioRecord stopped with code $read")
                        break
                    }
                }
            }, "livora-game-audio").apply {
                isDaemon = true
                start()
            }
            captureThread = thread
            status
        } catch (e: Exception) {
            Log.e(TAG, "[FAIL] Failed to start game audio capture: ${e.message}", e)
            listener.onTrackError(AudioTrackId.GAME, e)
            status = GameAudioStatus.ERROR
            status
        }
    }

    fun stop() {
        running.set(false)
        runCatching { audioRecord?.stop() }
        runCatching { captureThread?.join(300) }
        captureThread = null
        runCatching { audioRecord?.release() }
        audioRecord = null
        if (status == GameAudioStatus.ACTIVE) {
            status = GameAudioStatus.IDLE
        }
        Log.i(TAG, "[INFO] Game audio capture stopped")
    }
}
