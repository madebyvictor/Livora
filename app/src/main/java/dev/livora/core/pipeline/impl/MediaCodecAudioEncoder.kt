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
 * (fixing the illegal dequeueInputBuffer() call in callback mode) and monotonic
 * sample-counted presentation timestamps.
 */
class MediaCodecAudioEncoder {

    private var codec: MediaCodec? = null
    private val codecLock = Any()
    private var listener: AudioEncoderOutputListener? = null
    @Volatile private var started = false
    private val freeInputBuffers = ConcurrentLinkedQueue<Int>()

    private var configuredSampleRate = 48_000
    private var configuredChannelCount = 2
    private var totalInputFrames = 0L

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
        this.totalInputFrames = 0L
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

    fun start() {
        freeInputBuffers.clear()
        totalInputFrames = 0L
        started = true
        codec?.start()
        Log.i(TAG, "[INFO] Audio encoder started")
    }

    /**
     * Push raw 16-bit PCM audio frame into the next callback-provided input buffer.
     * Drops silently if the encoder temporarily falls behind rather than blocking capture.
     */
    fun encodePcm(pcmData: ByteArray) {
        synchronized(codecLock) {
            val c = codec ?: return
            if (!started || pcmData.isEmpty()) return

            val bytesPerFrame = configuredChannelCount * 2
            var offset = 0

            while (offset < pcmData.size) {
                val inputIndex = freeInputBuffers.poll() ?: return
                var queued = false
                try {
                    val inputBuffer = c.getInputBuffer(inputIndex) ?: run {
                        freeInputBuffers.offer(inputIndex)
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
                    val ptsUs = (totalInputFrames * 1_000_000L) / configuredSampleRate
                    totalInputFrames += (alignedChunk / bytesPerFrame)
                    c.queueInputBuffer(inputIndex, 0, alignedChunk, ptsUs, 0)
                    queued = true
                    offset += alignedChunk
                } catch (e: Exception) {
                    if (!queued) freeInputBuffers.offer(inputIndex)
                    Log.w(TAG, "[WARN] Error queuing audio PCM: ${e.message}")
                    return
                }
            }
        }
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
