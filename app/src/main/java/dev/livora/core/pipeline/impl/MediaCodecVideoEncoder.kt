package dev.livora.core.pipeline.impl

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.util.Log
import android.view.Surface
import dev.livora.core.pipeline.EncoderConfig
import dev.livora.core.pipeline.EncoderConfigException
import dev.livora.core.pipeline.EncoderOutputListener
import dev.livora.core.pipeline.VideoEncoder
import java.nio.ByteBuffer

private const val TAG = "[LivoraEncoder]"

/**
 * MediaCodec implementation of [VideoEncoder].
 *
 * Uses async MediaCodec callbacks (API 21+) so encoded frames are delivered
 * on the codec's internal callback thread without polling. Output is forwarded
 * to [EncoderOutputListener] which fans out to the RTMP muxer(s).
 *
 * The encoder's input is a [Surface] — the GPU compositor writes frames directly
 * into it. No CPU frame copy on the hot path.
 */
class MediaCodecVideoEncoder : VideoEncoder {

    private var codec: MediaCodec? = null
    private var _inputSurface: Surface? = null
    private var listener: EncoderOutputListener? = null
    private var config: EncoderConfig? = null
    private var started = false

    override fun configure(config: EncoderConfig) {
        this.config = config
        val format = buildMediaFormat(config)

        try {
            codec = MediaCodec.createByCodecName(config.encoderName).also { mc ->
                mc.setCallback(object : MediaCodec.Callback() {
                    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                        // Surface-mode encoder — input comes from the surface, not buffers.
                        // This callback is never called in surface mode.
                    }

                    override fun onOutputBufferAvailable(
                        codec: MediaCodec,
                        index: Int,
                        info: MediaCodec.BufferInfo
                    ) {
                        handleOutputBuffer(codec, index, info)
                    }

                    override fun onError(codec: MediaCodec, e: MediaCodec.CodecException) {
                        Log.e(TAG, "[FAIL] Encoder error: ${e.message}")
                        listener?.onEncoderError(e)
                    }

                    override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {
                        Log.i(TAG, "[INFO] Encoder output format changed: $format")
                        // SPS/PPS are embedded in key frames for RTMP streaming.
                    }
                })
                mc.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                _inputSurface = mc.createInputSurface()
            }
            Log.i(TAG, "[INFO] Encoder configured: ${config.encoderName} ${config.width}x${config.height} ${config.fps}fps ${config.bitrateBps / 1000}kbps")
        } catch (e: Exception) {
            throw EncoderConfigException("Failed to configure encoder: ${e.message}")
        }
    }

    override fun inputSurface(): Surface {
        return _inputSurface
            ?: throw IllegalStateException("Call configure() before inputSurface()")
    }

    override fun start() {
        val c = codec ?: throw IllegalStateException("Call configure() before start()")
        c.start()
        started = true
        Log.i(TAG, "[INFO] Encoder started")
    }

    override fun setOutputListener(listener: EncoderOutputListener) {
        this.listener = listener
    }

    override fun signalEndOfInput() {
        codec?.signalEndOfInputStream()
    }

    override fun release() {
        started = false
        runCatching { codec?.stop() }
        runCatching { codec?.release() }
        runCatching { _inputSurface?.release() }
        codec = null
        _inputSurface = null
        listener = null
        Log.i(TAG, "[INFO] Encoder released")
    }

    /**
     * Request a bitrate change mid-session (used by [ThermalGovernor] degradation).
     * Only takes effect if the codec has been started.
     */
    fun requestBitrateChange(newBitrateBps: Int) {
        if (!started) return
        val bundle = android.os.Bundle().apply {
            putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, newBitrateBps)
        }
        codec?.setParameters(bundle)
        Log.i(TAG, "[INFO] Encoder bitrate updated to ${newBitrateBps / 1000}kbps")
    }

    private fun handleOutputBuffer(
        codec: MediaCodec,
        index: Int,
        info: MediaCodec.BufferInfo
    ) {
        if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
            // SPS/PPS config frame — forward it so the muxer can set up headers
            val data = extractBuffer(codec, index, info)
            codec.releaseOutputBuffer(index, false)
            listener?.onEncodedFrame(data, info.presentationTimeUs, false)
            return
        }
        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) {
            codec.releaseOutputBuffer(index, false)
            listener?.onEndOfStream()
            return
        }
        if (info.size == 0) {
            codec.releaseOutputBuffer(index, false)
            return
        }

        val isKey = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
        val data = extractBuffer(codec, index, info)
        codec.releaseOutputBuffer(index, false)
        listener?.onEncodedFrame(data, info.presentationTimeUs, isKey)
    }

    private fun extractBuffer(
        codec: MediaCodec,
        index: Int,
        info: MediaCodec.BufferInfo
    ): ByteArray {
        val buffer: ByteBuffer = codec.getOutputBuffer(index)!!
        buffer.position(info.offset)
        buffer.limit(info.offset + info.size)
        val data = ByteArray(info.size)
        buffer.get(data)
        return data
    }

    private fun buildMediaFormat(config: EncoderConfig): MediaFormat {
        return MediaFormat.createVideoFormat(config.codecMime, config.width, config.height).apply {
            setInteger(MediaFormat.KEY_BIT_RATE, config.bitrateBps)
            setInteger(MediaFormat.KEY_FRAME_RATE, config.fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, config.iFrameIntervalSeconds)
            setInteger(
                MediaFormat.KEY_COLOR_FORMAT,
                MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface
            )
            // Request constant bitrate mode for RTMP — VBR causes rebuffering
            setInteger(
                MediaFormat.KEY_BITRATE_MODE,
                MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR
            )
        }
    }
}
