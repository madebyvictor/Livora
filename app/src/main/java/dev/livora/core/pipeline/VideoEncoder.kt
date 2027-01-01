package dev.livora.core.pipeline

import android.view.Surface

/**
 * Contract for the hardware video encoder stage of the pipeline.
 *
 * Implementations wrap MediaCodec. The surface returned by [inputSurface]
 * is what the GPU compositor writes frames into -- no CPU frame copy.
 */
interface VideoEncoder {

    fun configure(config: EncoderConfig)

    fun inputSurface(): Surface

    fun start()

    fun setOutputListener(listener: EncoderOutputListener)

    /** Request an immediate IDR sync frame (used by PC control channel). */
    fun requestKeyFrame() {}

    fun signalEndOfInput()

    fun release()
}

/**
 * Encoder configuration derived from [DeviceProfile] and user-selected preset.
 */
data class EncoderConfig(
    val codecMime: String,
    val encoderName: String,
    val width: Int,
    val height: Int,
    val fps: Int,
    val bitrateBps: Int,
    /** I-frame interval in seconds. 2s for live streaming, 1s recommended for LAN/USB. */
    val iFrameIntervalSeconds: Int = 2,
    /** Request MediaCodec low-latency flags when supported by device API level. */
    val lowLatency: Boolean = false,
    /** Prefer VBR over CBR for high-bitrate USB capture-card streaming (sharper motion). */
    val useHighQualityVbr: Boolean = false,
    /** Explicitly disable B-frames (0) to eliminate reorder latency for live capture. */
    val maxBFrames: Int = 0,
    /** Request High/Main codec profile where supported by the device encoder. */
    val preferHighProfile: Boolean = true
)

/** Receives raw encoded video data from the encoder. */
interface EncoderOutputListener {
    /** Optional codec configuration data (SPS/PPS for H.264, VPS/SPS/PPS for HEVC). */
    fun onCodecConfig(data: ByteArray, presentationTimeUs: Long) {}

    /** Called when encoder reports its final output MediaFormat (needed for MP4 muxing). */
    fun onOutputFormatChanged(format: android.media.MediaFormat) {}

    /** Called for each encoded video access unit ready to be muxed. */
    fun onEncodedFrame(data: ByteArray, presentationTimeUs: Long, isKeyFrame: Boolean)

    /** Called when the encoder has flushed and shut down cleanly. */
    fun onEndOfStream()

    /** Called on an unrecoverable encoder error. Pipeline must be torn down. */
    fun onEncoderError(cause: Throwable)
}

class EncoderConfigException(message: String) : Exception(message)
