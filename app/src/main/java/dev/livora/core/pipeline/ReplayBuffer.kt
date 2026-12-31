package dev.livora.core.pipeline

import android.util.Log
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "[LivoraReplayBuf]"

/**
 * Bounded ring buffer of encoded video frames for the reconnect window.
 *
 * Stores already-compressed frames (not raw) so memory usage is bounded
 * regardless of resolution. When the buffer is full, the oldest frame
 * is dropped (drop-oldest policy) — this is the correct choice for a
 * live stream reconnect: stale frames from 30+ seconds ago should never
 * be flushed to the ingest server.
 *
 * @param maxDurationMs Maximum buffered duration in milliseconds.
 *   Frames older than this are candidates for eviction.
 * @param maxSizeBytes Hard cap on total buffer memory in bytes.
 */
class ReplayBuffer(
    private val maxDurationMs: Long = 10_000L,
    private val maxSizeBytes: Long = 50L * 1024 * 1024 // 50 MB
) {
    data class EncodedFrame(
        val data: ByteArray,
        val presentationTimeUs: Long,
        val isKeyFrame: Boolean,
        val capturedAtMs: Long = System.currentTimeMillis()
    )

    private val frames = ArrayDeque<EncodedFrame>()
    private var currentSizeBytes = 0L
    private val draining = AtomicBoolean(false)

    @Synchronized
    fun push(frame: EncodedFrame) {
        if (draining.get()) return

        // Evict oldest frames if over size or duration limit
        while (frames.isNotEmpty()) {
            val oldest = frames.first()
            val oldestAgeMs = System.currentTimeMillis() - oldest.capturedAtMs
            if (currentSizeBytes + frame.data.size > maxSizeBytes || oldestAgeMs > maxDurationMs) {
                val evicted = frames.removeFirst()
                currentSizeBytes -= evicted.data.size
                Log.i(TAG, "[INFO] Buffer evicted frame (age=${oldestAgeMs}ms, size=${evicted.data.size}B)")
            } else {
                break
            }
        }

        frames.addLast(frame)
        currentSizeBytes += frame.data.size
    }

    /**
     * Returns all buffered frames ordered oldest-first, then clears the buffer.
     * Returns empty list if the oldest frame is beyond [stalenessWindowMs].
     */
    @Synchronized
    fun drainForFlush(stalenessWindowMs: Long = maxDurationMs): List<EncodedFrame> {
        draining.set(true)
        if (frames.isEmpty()) {
            draining.set(false)
            return emptyList()
        }
        val oldest = frames.first()
        val age = System.currentTimeMillis() - oldest.capturedAtMs
        return if (age > stalenessWindowMs) {
            Log.w(TAG, "[WARN] Buffer too stale (${age}ms) — dropping all ${frames.size} frames")
            frames.clear()
            currentSizeBytes = 0L
            draining.set(false)
            emptyList()
        } else {
            val result = frames.toList()
            frames.clear()
            currentSizeBytes = 0L
            draining.set(false)
            Log.i(TAG, "[INFO] Flushing ${result.size} buffered frames")
            result
        }
    }

    @Synchronized
    fun clear() {
        frames.clear()
        currentSizeBytes = 0L
    }

    /**
     * Returns a snapshot copy of all current buffered frames ordered oldest-first
     * without clearing the buffer. Used for saving instant clips.
     */
    @Synchronized
    fun snapshot(): List<EncodedFrame> {
        return frames.toList()
    }

    val size: Int @Synchronized get() = frames.size
    val sizeBytes: Long @Synchronized get() = currentSizeBytes
}
