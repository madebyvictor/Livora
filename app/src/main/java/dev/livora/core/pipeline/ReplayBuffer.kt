package dev.livora.core.pipeline

import android.os.SystemClock
import android.util.Log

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
    private val maxDurationMs: Long = 30_000L,
    // Keep default heap footprint conservative (48 MB) so snapshot() + live encoding
    // stay safely inside standard 192-256 MB Android app heaps without largeHeap.
    private val maxSizeBytes: Long = 48L * 1024 * 1024
) {
    data class EncodedFrame(
        val data: ByteArray,
        val presentationTimeUs: Long,
        val isKeyFrame: Boolean,
        val capturedAtMs: Long = SystemClock.elapsedRealtime()
    )

    private val frames = ArrayDeque<EncodedFrame>()
    private var currentSizeBytes = 0L

    @Synchronized
    fun push(frame: EncodedFrame) {
        val nowMs = SystemClock.elapsedRealtime()
        // Evict oldest frames if over size or duration limit
        while (frames.isNotEmpty()) {
            val oldest = frames.first()
            val oldestAgeMs = nowMs - oldest.capturedAtMs
            if (currentSizeBytes + frame.data.size > maxSizeBytes || oldestAgeMs > maxDurationMs) {
                val evicted = frames.removeFirst()
                currentSizeBytes -= evicted.data.size
            } else {
                break
            }
        }

        frames.addLast(frame)
        currentSizeBytes += frame.data.size
    }

    /** Returns the age in seconds of the oldest currently buffered frame. */
    @Synchronized
    fun bufferedSeconds(): Float {
        if (frames.isEmpty()) return 0f
        return ((SystemClock.elapsedRealtime() - frames.first().capturedAtMs).coerceAtLeast(0L)) / 1000f
    }

    /**
     * Returns all buffered frames ordered oldest-first, then clears the buffer.
     * Returns empty list if the oldest frame is beyond [stalenessWindowMs].
     */
    @Synchronized
    fun drainForFlush(stalenessWindowMs: Long = maxDurationMs): List<EncodedFrame> {
        if (frames.isEmpty()) return emptyList()
        val oldest = frames.first()
        val age = SystemClock.elapsedRealtime() - oldest.capturedAtMs
        return if (age > stalenessWindowMs) {
            Log.w(TAG, "[WARN] Buffer too stale (${age}ms) -- dropping all ${frames.size} frames")
            frames.clear()
            currentSizeBytes = 0L
            emptyList()
        } else {
            val result = frames.toList()
            frames.clear()
            currentSizeBytes = 0L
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
