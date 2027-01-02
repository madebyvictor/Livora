package dev.livora.core.pipeline.impl

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.util.Log

private const val TAG = "[LivoraAudioEnc]"

interface AudioEncoderOutputListener {
    /** Optional AAC AudioSpecificConfig (CSD) buffer. */
    fun onAudioCodecConfig(data: ByteArray) {}
    fun onAudioOutputFormatChanged(format: MediaFormat) {}
    fun onAudioEncodedFrame(data: ByteArray, presentationTimeUs: Long)
    fun onAudioEncoderError(cause: Throwable)
}

/**
 * Async MediaCodec implementation for AAC-LC audio encoding.
 *
 * Key smoothness & sync guarantees:
 * - Runs MediaCodec callbacks on a dedicated THREAD_PRIORITY_AUDIO HandlerThread so
 *   gameplay CPU load and main-thread stalls do not starve AAC buffer recycling.
 * - Buffers up to ~680 ms (32 chunks) of timestamped PCM when all encoder input slots
 *   are temporarily busy instead of dropping audio immediately ("sound cutting").
 * - Uses sample-accurate timestamps locked to CLOCK_MONOTONIC (System.nanoTime() / 1000L)
 *   with an 80 ms deadband snap so audio stays locked to video even across stalls.
 */
class MediaCodecAudioEncoder {

    private data class PendingPcm(
        val data: ByteArray,
        val offset: Int,
        val ptsUs: Long
    )

    private var codec: MediaCodec? = null
    private var callbackThread: HandlerThread? = null
    private var callbackHandler: Handler? = null
    private val codecLock = Any()
    private var listener: AudioEncoderOutputListener? = null
    @Volatile private var started = false
    private val freeInputBuffers = ArrayDeque<Int>()
    private val pendingPcm = ArrayDeque<PendingPcm>()

    private var configuredSampleRate = 48_000
    private var configuredChannelCount = 2
    private var anchorUs = -1L
    private var framesSinceAnchor = 0L
    private var lastQueuedPtsUs = -1L
    private var droppedChunks = 0L
    private var gapSnaps = 0L
    private var maxGapUs = 0L
    private var maxQueueDepth = 0
    private var lastDiagLogMs = 0L

    var outputFormat: MediaFormat? = null
        private set

    fun configure(
        sampleRate: Int = 48_000,
        channelCount: Int = 2,
        bitrateBps: Int = 128_000,
        listener: AudioEncoderOutputListener
    ) {
        stopCallbackThread()
        synchronized(codecLock) {
            this.listener = listener
            this.configuredSampleRate = sampleRate
            this.configuredChannelCount = channelCount
            resetClockState()
            freeInputBuffers.clear()
            pendingPcm.clear()
        }

        val thread = HandlerThread("livora-audio-enc", Process.THREAD_PRIORITY_AUDIO).apply { start() }
        val handler = Handler(thread.looper)
        callbackThread = thread
        callbackHandler = handler

        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, sampleRate, channelCount).apply {
            setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps)
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 32768)
        }

        try {
            val mc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
            mc.setCallback(object : MediaCodec.Callback() {
                override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                    synchronized(codecLock) {
                        if (!started || this@MediaCodecAudioEncoder.codec !== codec) return
                        freeInputBuffers.addLast(index)
                        drainPendingLocked(codec)
                    }
                }

                override fun onOutputBufferAvailable(
                    codec: MediaCodec,
                    index: Int,
                    info: MediaCodec.BufferInfo
                ) {
                    if (!started) {
                        runCatching { codec.releaseOutputBuffer(index, false) }
                        return
                    }
                    val data = runCatching {
                        val outBuf = codec.getOutputBuffer(index) ?: return@runCatching null
                        if (info.size <= 0) return@runCatching null
                        outBuf.position(info.offset)
                        outBuf.limit(info.offset + info.size)
                        ByteArray(info.size).also { outBuf.get(it) }
                    }.getOrNull()
                    if (data != null) {
                        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                            this@MediaCodecAudioEncoder.listener?.onAudioCodecConfig(data)
                        } else {
                            this@MediaCodecAudioEncoder.listener?.onAudioEncodedFrame(data, info.presentationTimeUs)
                        }
                    }
                    runCatching { codec.releaseOutputBuffer(index, false) }
                }

                override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) {
                    Log.e(TAG, "[FAIL] Audio encoder error: ${e.message}")
                    this@MediaCodecAudioEncoder.listener?.onAudioEncoderError(e)
                }

                override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {
                    Log.i(TAG, "[INFO] Audio encoder output format: $format")
                    outputFormat = format
                    this@MediaCodecAudioEncoder.listener?.onAudioOutputFormatChanged(format)
                }
            }, handler)
            mc.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            synchronized(codecLock) {
                codec = mc
            }
            Log.i(TAG, "[INFO] Audio encoder configured (AAC-LC ${sampleRate}Hz ${channelCount}ch ${bitrateBps / 1000}kbps, prio=AUDIO, queue=$MAX_PENDING_CHUNKS)")
        } catch (e: Exception) {
            stopCallbackThread()
            Log.e(TAG, "[FAIL] Failed to configure audio encoder: ${e.message}", e)
            throw e
        }
    }

    private fun stopCallbackThread() {
        val t = callbackThread
        callbackThread = null
        callbackHandler = null
        if (t != null) {
            runCatching { t.quitSafely() }
            runCatching { t.join(300) }
        }
    }

    private fun resetClockState() {
        anchorUs = -1L
        framesSinceAnchor = 0L
        lastQueuedPtsUs = -1L
        droppedChunks = 0L
        gapSnaps = 0L
        maxGapUs = 0L
        maxQueueDepth = 0
        lastDiagLogMs = 0L
    }

    private fun currentCursorUs(): Long =
        anchorUs + (framesSinceAnchor * 1_000_000L) / configuredSampleRate

    private fun maybeLogDiagnostics(nowMs: Long) {
        if ((droppedChunks == 0L && gapSnaps == 0L && maxQueueDepth < 8) || nowMs - lastDiagLogMs < 5_000L) return
        if (droppedChunks > 0L || gapSnaps > 0L) {
            Log.w(TAG, "[WARN] Audio sync stats: droppedChunks=$droppedChunks gapSnaps=$gapSnaps maxGapMs=${maxGapUs / 1000L} maxQ=$maxQueueDepth")
        } else {
            Log.i(TAG, "[INFO] Audio queue buffered peak=$maxQueueDepth/$MAX_PENDING_CHUNKS (0 drops)")
        }
        droppedChunks = 0L
        gapSnaps = 0L
        maxGapUs = 0L
        maxQueueDepth = 0
        lastDiagLogMs = nowMs
    }

    fun start() {
        synchronized(codecLock) {
            freeInputBuffers.clear()
            pendingPcm.clear()
            resetClockState()
            started = true
            codec?.start()
        }
        Log.i(TAG, "[INFO] Audio encoder started")
    }

    /**
     * Enqueue raw 16-bit PCM audio with a CLOCK_MONOTONIC timestamp and drain immediately
     * into any available encoder input buffers. If all encoder slots are briefly busy during
     * gameplay or GC spikes, chunks wait in [pendingPcm] (~680 ms cushion) instead of cutting out.
     */
    fun encodePcm(pcmData: ByteArray) {
        synchronized(codecLock) {
            val c = codec ?: return
            if (!started || pcmData.isEmpty()) return

            val bytesPerFrame = configuredChannelCount * 2
            val totalCallFrames = pcmData.size / bytesPerFrame
            if (totalCallFrames <= 0) return

            val nowUs = System.nanoTime() / 1000L
            val callDurationUs = (totalCallFrames * 1_000_000L) / configuredSampleRate
            val chunkStartUs = nowUs - callDurationUs

            if (anchorUs < 0L) {
                anchorUs = chunkStartUs
                framesSinceAnchor = 0L
            } else {
                val driftUs = chunkStartUs - currentCursorUs()
                if (driftUs > SYNC_SNAP_THRESHOLD_US) {
                    anchorUs = chunkStartUs
                    framesSinceAnchor = 0L
                    gapSnaps++
                    if (driftUs > maxGapUs) maxGapUs = driftUs
                } else if (driftUs < -SYNC_SNAP_THRESHOLD_US && lastQueuedPtsUs >= 0L && chunkStartUs > lastQueuedPtsUs + 1_000L) {
                    anchorUs = chunkStartUs
                    framesSinceAnchor = 0L
                }
            }

            val ptsUs = currentCursorUs()
            framesSinceAnchor += totalCallFrames

            if (pendingPcm.size >= MAX_PENDING_CHUNKS) {
                // Extreme stall (>680 ms): drop oldest chunk so audio never falls stale.
                pendingPcm.removeFirst()
                droppedChunks++
            }
            pendingPcm.addLast(PendingPcm(pcmData, 0, ptsUs))
            drainPendingLocked(c)
            if (pendingPcm.size > maxQueueDepth) maxQueueDepth = pendingPcm.size
            maybeLogDiagnostics(nowUs / 1000L)
        }
    }

    private fun drainPendingLocked(c: MediaCodec) {
        val bytesPerFrame = configuredChannelCount * 2
        while (freeInputBuffers.isNotEmpty() && pendingPcm.isNotEmpty()) {
            val head = pendingPcm.removeFirst()
            val remaining = head.data.size - head.offset
            if (remaining < bytesPerFrame) continue

            val inputIndex = freeInputBuffers.removeFirst()
            var queued = false
            try {
                val inputBuffer = c.getInputBuffer(inputIndex) ?: run {
                    freeInputBuffers.addFirst(inputIndex)
                    pendingPcm.addFirst(head)
                    return
                }
                inputBuffer.clear()
                val chunk = minOf(inputBuffer.remaining(), remaining)
                val alignedChunk = chunk - (chunk % bytesPerFrame)
                if (alignedChunk <= 0) {
                    freeInputBuffers.addFirst(inputIndex)
                    pendingPcm.addFirst(head)
                    return
                }
                inputBuffer.put(head.data, head.offset, alignedChunk)
                var ptsUs = head.ptsUs
                if (lastQueuedPtsUs >= 0L && ptsUs <= lastQueuedPtsUs) {
                    ptsUs = lastQueuedPtsUs + 1_000L
                }
                lastQueuedPtsUs = ptsUs
                c.queueInputBuffer(inputIndex, 0, alignedChunk, ptsUs, 0)
                queued = true

                val nextOffset = head.offset + alignedChunk
                if (nextOffset + bytesPerFrame <= head.data.size) {
                    val consumedFrames = alignedChunk / bytesPerFrame
                    val nextPtsUs = head.ptsUs + (consumedFrames * 1_000_000L) / configuredSampleRate
                    pendingPcm.addFirst(PendingPcm(head.data, nextOffset, nextPtsUs))
                }
            } catch (e: Exception) {
                if (!queued) {
                    freeInputBuffers.addFirst(inputIndex)
                }
                Log.w(TAG, "[WARN] Error queuing audio PCM: ${e.message}")
                return
            }
        }
    }

    fun release() {
        synchronized(codecLock) {
            started = false
            freeInputBuffers.clear()
            pendingPcm.clear()
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            codec = null
            listener = null
        }
        stopCallbackThread()
        Log.i(TAG, "[INFO] Audio encoder released")
    }

    companion object {
        // Deadband keeping steady-state 21.33 ms AAC chunks jitter-free while bounding drift.
        private const val SYNC_SNAP_THRESHOLD_US = 80_000L
        // 32 x 21.33 ms (~680 ms, ~128 KB) staging cushion against software AAC CPU stalls.
        private const val MAX_PENDING_CHUNKS = 32
    }
}
