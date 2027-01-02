package dev.livora.core.pipeline.impl

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.util.Log
import java.util.concurrent.ConcurrentLinkedQueue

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
 * Uses a lock-free input index queue fed by [MediaCodec.Callback.onInputBufferAvailable]
 * (fixing the illegal dequeueInputBuffer() call in callback mode) and sample-accurate
 * timestamps locked to CLOCK_MONOTONIC (System.nanoTime() / 1000L) so audio stays in
 * sync with MediaProjection/EGL video even across CPU, GC, or AudioRecord stalls.
 */
class MediaCodecAudioEncoder {

    private var codec: MediaCodec? = null
    private val codecLock = Any()
    private var listener: AudioEncoderOutputListener? = null
    @Volatile private var started = false
    private val freeInputBuffers = ConcurrentLinkedQueue<Int>()

    private var configuredSampleRate = 48_000
    private var configuredChannelCount = 2
    private var anchorUs = -1L
    private var framesSinceAnchor = 0L
    private var lastQueuedPtsUs = -1L
    private var droppedChunks = 0L
    private var gapSnaps = 0L
    private var maxGapUs = 0L
    private var lastDiagLogMs = 0L

    var outputFormat: MediaFormat? = null
        private set

    fun configure(
        sampleRate: Int = 48_000,
        channelCount: Int = 2,
        bitrateBps: Int = 128_000,
        listener: AudioEncoderOutputListener
    ) {
        this.listener = listener
        this.configuredSampleRate = sampleRate
        this.configuredChannelCount = channelCount
        resetClockState()
        freeInputBuffers.clear()

        val format = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, sampleRate, channelCount).apply {
            setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrateBps)
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 32768)
        }

        try {
            codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC).also { mc ->
                mc.setCallback(object : MediaCodec.Callback() {
                    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                        if (started) {
                            freeInputBuffers.offer(index)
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
                })
                mc.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            }
            Log.i(TAG, "[INFO] Audio encoder configured (AAC-LC ${sampleRate}Hz ${channelCount}ch ${bitrateBps / 1000}kbps)")
        } catch (e: Exception) {
            Log.e(TAG, "[FAIL] Failed to configure audio encoder: ${e.message}", e)
            throw e
        }
    }

    private fun resetClockState() {
        anchorUs = -1L
        framesSinceAnchor = 0L
        lastQueuedPtsUs = -1L
        droppedChunks = 0L
        gapSnaps = 0L
        maxGapUs = 0L
        lastDiagLogMs = 0L
    }

    private fun currentCursorUs(): Long =
        anchorUs + (framesSinceAnchor * 1_000_000L) / configuredSampleRate

    private fun maybeLogDiagnostics(nowMs: Long) {
        if ((droppedChunks == 0L && gapSnaps == 0L) || nowMs - lastDiagLogMs < 5_000L) return
        Log.w(TAG, "[WARN] Audio sync stats: droppedChunks=$droppedChunks gapSnaps=$gapSnaps maxGapMs=${maxGapUs / 1000L}")
        droppedChunks = 0L
        gapSnaps = 0L
        maxGapUs = 0L
        lastDiagLogMs = nowMs
    }

    fun start() {
        freeInputBuffers.clear()
        resetClockState()
        started = true
        codec?.start()
        Log.i(TAG, "[INFO] Audio encoder started")
    }

    /**
     * Push raw 16-bit PCM audio frame into the next callback-provided input buffer.
     *
     * Preserves exact sample-accurate AAC spacing in steady state (zero jitter), while
     * advancing past dropped buffers and snapping forward when CLOCK_MONOTONIC moves ahead
     * by more than 80 ms (e.g. AudioRecord stall or GC pause) to prevent cumulative drift.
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
                    // Wall clock moved ahead (AudioRecord overrun, GC pause, or dropped encoder input).
                    anchorUs = chunkStartUs
                    framesSinceAnchor = 0L
                    gapSnaps++
                    if (driftUs > maxGapUs) maxGapUs = driftUs
                } else if (driftUs < -SYNC_SNAP_THRESHOLD_US && lastQueuedPtsUs >= 0L && chunkStartUs > lastQueuedPtsUs + 1_000L) {
                    anchorUs = chunkStartUs
                    framesSinceAnchor = 0L
                }
            }

            var offset = 0
            while (offset < pcmData.size) {
                val inputIndex = freeInputBuffers.poll()
                if (inputIndex == null) {
                    // Account for dropped frames immediately so single drops never accumulate drift.
                    val droppedFrames = (pcmData.size - offset) / bytesPerFrame
                    framesSinceAnchor += droppedFrames
                    droppedChunks++
                    maybeLogDiagnostics(nowUs / 1000L)
                    return
                }
                var queued = false
                try {
                    val inputBuffer = c.getInputBuffer(inputIndex) ?: run {
                        freeInputBuffers.offer(inputIndex)
                        val droppedFrames = (pcmData.size - offset) / bytesPerFrame
                        framesSinceAnchor += droppedFrames
                        droppedChunks++
                        maybeLogDiagnostics(nowUs / 1000L)
                        return
                    }
                    inputBuffer.clear()
                    val chunk = minOf(inputBuffer.remaining(), pcmData.size - offset)
                    // Keep frame alignment for 16-bit PCM.
                    val alignedChunk = chunk - (chunk % bytesPerFrame)
                    if (alignedChunk <= 0) {
                        freeInputBuffers.offer(inputIndex)
                        return
                    }
                    inputBuffer.put(pcmData, offset, alignedChunk)
                    var ptsUs = currentCursorUs()
                    if (lastQueuedPtsUs >= 0L && ptsUs <= lastQueuedPtsUs) {
                        ptsUs = lastQueuedPtsUs + 1_000L
                    }
                    lastQueuedPtsUs = ptsUs
                    framesSinceAnchor += (alignedChunk / bytesPerFrame)
                    c.queueInputBuffer(inputIndex, 0, alignedChunk, ptsUs, 0)
                    queued = true
                    offset += alignedChunk
                } catch (e: Exception) {
                    if (!queued) freeInputBuffers.offer(inputIndex)
                    Log.w(TAG, "[WARN] Error queuing audio PCM: ${e.message}")
                    return
                }
            }
            maybeLogDiagnostics(nowUs / 1000L)
        }
    }

    companion object {
        // Deadband keeping steady-state 21.33 ms AAC chunks jitter-free while bounding drift.
        private const val SYNC_SNAP_THRESHOLD_US = 80_000L
    }

    fun release() {
        synchronized(codecLock) {
            started = false
            freeInputBuffers.clear()
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            codec = null
            listener = null
        }
        Log.i(TAG, "[INFO] Audio encoder released")
    }
}
