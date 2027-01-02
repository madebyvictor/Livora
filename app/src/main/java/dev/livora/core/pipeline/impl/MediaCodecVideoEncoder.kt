package dev.livora.core.pipeline.impl

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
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
 * Uses async MediaCodec callbacks with a GPU Surface input (zero CPU frame copy).
 * Separates codec configuration (SPS/PPS/VPS) from IDR keyframes and P-frames so
 * transports like [TcpLanMuxer] can emit explicit `VIDEO_CONFIG` packets.
 */
class MediaCodecVideoEncoder : VideoEncoder {

    private var codec: MediaCodec? = null
    private var _inputSurface: Surface? = null
    private var listener: EncoderOutputListener? = null
    private var config: EncoderConfig? = null
    private val codecLock = Any()
    @Volatile private var started = false

    var outputFormat: MediaFormat? = null
        private set

    override fun configure(config: EncoderConfig) {
        this.config = config
        val format = buildMediaFormat(config)

        try {
            codec = configureCodecWithFallback(config, format)
            Log.i(
                TAG,
                "[INFO] Encoder configured: ${config.encoderName} (${config.codecMime}) " +
                    "${config.width}x${config.height} ${config.fps}fps ${config.bitrateBps / 1000}kbps " +
                    "lowLatency=${config.lowLatency} vbr=${config.useHighQualityVbr}"
            )
        } catch (e: Exception) {
            throw EncoderConfigException("Failed to configure encoder: ${e.message}")
        }
    }

    /**
     * Try configuring with High/Main profile + zero B-frames first; if a quirky SoC rejects
     * the optional profile override, fall back cleanly to default profile with low latency.
     */
    private fun configureCodecWithFallback(config: EncoderConfig, preferredFormat: MediaFormat): MediaCodec {
        val candidates = mutableListOf(preferredFormat)
        if (config.preferHighProfile) {
            candidates.add(buildMediaFormat(config, includeProfile = false, safeBaseline = false))
        }
        candidates.add(buildMediaFormat(config, includeProfile = false, safeBaseline = true))
        var lastError: Exception? = null
        for ((idx, fmt) in candidates.withIndex()) {
            val mc = MediaCodec.createByCodecName(config.encoderName)
            try {
                mc.setCallback(object : MediaCodec.Callback() {
                    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
                        // Surface-mode encoder -- input comes from EGL surface.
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
                        outputFormat = format
                        listener?.onOutputFormatChanged(format)
                    }
                })
                mc.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                _inputSurface = mc.createInputSurface()
                return mc
            } catch (e: Exception) {
                lastError = e
                runCatching { mc.release() }
                if (idx == 0 && candidates.size > 1) {
                    Log.w(TAG, "[WARN] Encoder rejected profile override; retrying default profile: ${e.message}")
                }
            }
        }
        throw lastError ?: IllegalStateException("Failed to configure MediaCodec")
    }

    /** Returns color matrix name reported by encoder ("bt709", "bt601", "bt2020"). */
    fun colorStandardName(): String {
        val fmt = outputFormat
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && fmt != null && fmt.containsKey(MediaFormat.KEY_COLOR_STANDARD)) {
            return when (fmt.getInteger(MediaFormat.KEY_COLOR_STANDARD)) {
                MediaFormat.COLOR_STANDARD_BT601_PAL, MediaFormat.COLOR_STANDARD_BT601_NTSC -> "bt601"
                MediaFormat.COLOR_STANDARD_BT2020 -> "bt2020"
                else -> "bt709"
            }
        }
        return "bt709"
    }

    /** Returns color range name reported by encoder ("limited" or "full"). */
    fun colorRangeName(): String {
        val fmt = outputFormat
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && fmt != null && fmt.containsKey(MediaFormat.KEY_COLOR_RANGE)) {
            return if (fmt.getInteger(MediaFormat.KEY_COLOR_RANGE) == MediaFormat.COLOR_RANGE_FULL) {
                "full"
            } else {
                "limited"
            }
        }
        return "limited"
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

    override fun requestKeyFrame() {
        synchronized(codecLock) {
            if (!started) return
            val bundle = Bundle().apply {
                putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0)
            }
            runCatching { codec?.setParameters(bundle) }
                .onSuccess { Log.i(TAG, "[INFO] Requested IDR sync frame") }
                .onFailure { Log.w(TAG, "[WARN] Failed to request sync frame: ${it.message}") }
        }
    }

    override fun signalEndOfInput() {
        synchronized(codecLock) {
            runCatching { codec?.signalEndOfInputStream() }
        }
    }

    override fun release() {
        synchronized(codecLock) {
            started = false
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            runCatching { _inputSurface?.release() }
            codec = null
            _inputSurface = null
            listener = null
        }
        Log.i(TAG, "[INFO] Encoder released")
    }

    fun requestBitrateChange(newBitrateBps: Int) {
        synchronized(codecLock) {
            if (!started) return
            val bundle = Bundle().apply {
                putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, newBitrateBps)
            }
            runCatching { codec?.setParameters(bundle) }
                .onSuccess { Log.i(TAG, "[INFO] Encoder bitrate updated to ${newBitrateBps / 1000}kbps") }
                .onFailure { Log.w(TAG, "[WARN] Bitrate update failed: ${it.message}") }
        }
    }

    private fun handleOutputBuffer(
        codec: MediaCodec,
        index: Int,
        info: MediaCodec.BufferInfo
    ) {
        val outListener: EncoderOutputListener?
        val isConfig = info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0
        val isEos = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
        val isKey = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
        val data: ByteArray
        synchronized(codecLock) {
            if (!started || this.codec !== codec) {
                runCatching { codec.releaseOutputBuffer(index, false) }
                return
            }
            outListener = listener
            data = if (!isEos && info.size > 0) extractBuffer(codec, index, info) else ByteArray(0)
            runCatching { codec.releaseOutputBuffer(index, false) }
        }
        when {
            isConfig -> if (data.isNotEmpty()) outListener?.onCodecConfig(data, info.presentationTimeUs)
            isEos -> outListener?.onEndOfStream()
            info.size == 0 -> Unit
            data.isNotEmpty() -> outListener?.onEncodedFrame(data, info.presentationTimeUs, isKey)
        }
    }

    private fun extractBuffer(
        codec: MediaCodec,
        index: Int,
        info: MediaCodec.BufferInfo
    ): ByteArray {
        return runCatching {
            val buffer: ByteBuffer = codec.getOutputBuffer(index) ?: return@runCatching ByteArray(0)
            buffer.position(info.offset)
            buffer.limit(info.offset + info.size)
            ByteArray(info.size).also { buffer.get(it) }
        }.getOrDefault(ByteArray(0))
    }

    private fun buildMediaFormat(
        config: EncoderConfig,
        includeProfile: Boolean = config.preferHighProfile,
        safeBaseline: Boolean = false
    ): MediaFormat {
        return MediaFormat.createVideoFormat(config.codecMime, config.width, config.height).apply {
            setInteger(MediaFormat.KEY_BIT_RATE, config.bitrateBps)
            setInteger(MediaFormat.KEY_FRAME_RATE, config.fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, config.iFrameIntervalSeconds)
            setInteger(
                MediaFormat.KEY_COLOR_FORMAT,
                MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface
            )
            setInteger(
                MediaFormat.KEY_BITRATE_MODE,
                if (config.useHighQualityVbr && !safeBaseline) {
                    MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_VBR
                } else {
                    MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR
                }
            )
            if (!safeBaseline) {
                // Tag consistent BT.709 limited-range SDR so PC shader matches phone colors accurately.
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                    setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
                    setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
                    setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
                }
                // Eliminate B-frame reorder latency (+33-66ms saved on encoders that default to B-frames).
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    setInteger(MediaFormat.KEY_MAX_B_FRAMES, config.maxBFrames)
                }
            }
            if (includeProfile) {
                if (config.codecMime.equals(MediaFormat.MIMETYPE_VIDEO_AVC, ignoreCase = true)) {
                    setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileHigh)
                } else if (config.codecMime.equals(MediaFormat.MIMETYPE_VIDEO_HEVC, ignoreCase = true)) {
                    setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.HEVCProfileMain)
                }
            }
            if (!safeBaseline) {
                // Keep real-time encoder priority and target operating rate even in RTMP mode
                // so MediaTek/Qualcomm encoders hold full 60 fps clocks under game load.
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                setInteger(MediaFormat.KEY_OPERATING_RATE, config.fps)
            }
            if (config.lowLatency && !safeBaseline) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
            }
        }
    }
}
