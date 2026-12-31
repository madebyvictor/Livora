package dev.livora.core.pipeline

/**
 * Logical audio track identifiers for multi-track transports (e.g. LVR1 PC receiver).
 */
enum class AudioTrackId(val wirePacketType: Byte) {
    GAME(0x05),
    MIC(0x06)
}

/**
 * Audio codec tags carried in the LVR1 frame header flags (bits 0..1).
 */
enum class AudioTrackCodec(val wireFlag: Int, val wireName: String) {
    PCM_S16LE(0, "pcm_s16_le"),
    AAC_LC(1, "aac_lc"),
    OPUS(2, "opus")
}

/**
 * Contract for the muxer/transport layer.
 *
 * A muxer accepts encoded video (and optionally audio) bytes and delivers
 * them to a destination -- RTMP ingest, local MP4 file, PC LAN/USB receiver, or all in parallel.
 */
interface StreamMuxer {

    /**
     * Connect to the destination (RTMP socket, file handle, TCP receiver, etc.).
     * Suspending -- performs the handshake before returning.
     *
     * @throws MuxerConnectionException on failure.
     */
    suspend fun connect(destination: StreamDestination)

    /**
     * Optional codec configuration packet (SPS/PPS for H.264 or VPS/SPS/PPS for HEVC).
     * Implementations that require explicit config packets override this.
     */
    suspend fun writeVideoConfig(
        data: ByteArray,
        presentationTimeUs: Long
    ) {}

    /**
     * Write a video packet to the destination.
     * Must only be called after a successful [connect].
     */
    suspend fun writeVideo(
        data: ByteArray,
        presentationTimeUs: Long,
        isKeyFrame: Boolean
    )

    /**
     * Write a single-track encoded audio packet (legacy RTMP/MP4 path).
     */
    suspend fun writeAudio(
        data: ByteArray,
        presentationTimeUs: Long
    ) {}

    /**
     * Write a track-separated audio packet (Livora 2.0 Game / Mic separation).
     */
    suspend fun writeAudioTrack(
        trackId: AudioTrackId,
        data: ByteArray,
        presentationTimeUs: Long,
        codec: AudioTrackCodec = AudioTrackCodec.PCM_S16LE
    ) {}

    /**
     * Flush pending packets and close the connection cleanly.
     */
    suspend fun disconnect()

    /** Returns true if currently connected and able to accept writes. */
    val isConnected: Boolean
}

/**
 * Where this muxer should send output.
 */
sealed class StreamDestination {
    /** RTMPS endpoint for a live streaming platform. */
    data class RtmpEndpoint(
        val url: String,
        /** Stream key held only in memory -- never persisted in this class. */
        val streamKey: String
    ) : StreamDestination()

    /** Local MP4 file for recording/clip export. */
    data class LocalFile(val absolutePath: String) : StreamDestination()

    /** Livora 2.0 Windows PC receiver over USB (`adb reverse` -> 127.0.0.1) or Wi-Fi LAN. */
    data class TcpLanEndpoint(
        val host: String,
        val port: Int = 19870,
        val isUsbTunnel: Boolean = false
    ) : StreamDestination()
}

class MuxerConnectionException(message: String, cause: Throwable? = null) : Exception(message, cause)
class MuxerWriteException(message: String, cause: Throwable? = null) : Exception(message, cause)
