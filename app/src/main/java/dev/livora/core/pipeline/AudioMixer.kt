package dev.livora.core.pipeline

import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.min

/**
 * Lightweight PCM-16LE stereo mixer used only to feed the single-track
 * [dev.livora.core.pipeline.impl.MediaCodecAudioEncoder] for RTMP/MP4 targets.
 *
 * PC streaming ([dev.livora.core.pipeline.impl.TcpLanMuxer]) always receives
 * the unmixed Game and Mic tracks separately.
 */
class AudioMixer(
    @Volatile var gameGain: Float = 1.0f,
    @Volatile var micGain: Float = 1.0f
) {
    private val gameLock = Any()
    private var latestGameStereo: ByteArray? = null

    fun submitGameStereoPcm(pcmData: ByteArray) {
        synchronized(gameLock) {
            latestGameStereo = pcmData
        }
    }

    /**
     * Mix a newly arrived mic chunk (mono or stereo) with the most recent game chunk
     * into stereo PCM-16LE. If game audio is disabled/absent, returns mic upmixed to stereo.
     */
    fun mixWithMic(micPcm: ByteArray, micChannels: Int): ByteArray {
        val gameBytes = synchronized(gameLock) {
            val g = latestGameStereo
            latestGameStereo = null
            g
        }

        val micFrames = micPcm.size / (micChannels.coerceAtLeast(1) * 2)
        if (micFrames <= 0) return ByteArray(0)

        val out = ByteArray(micFrames * 4)
        val outBuf = ByteBuffer.wrap(out).order(ByteOrder.LITTLE_ENDIAN)
        val micBuf = ByteBuffer.wrap(micPcm).order(ByteOrder.LITTLE_ENDIAN)
        val gameBuf = gameBytes?.let { ByteBuffer.wrap(it).order(ByteOrder.LITTLE_ENDIAN) }
        val gameFrames = if (gameBytes != null) gameBytes.size / 4 else 0
        val overlapFrames = min(micFrames, gameFrames)

        for (i in 0 until micFrames) {
            val mL = micBuf.getShort(i * micChannels * 2).toFloat()
            val mR = if (micChannels >= 2) {
                micBuf.getShort(i * micChannels * 2 + 2).toFloat()
            } else {
                mL
            }

            val gL: Float
            val gR: Float
            if (gameBuf != null && i < overlapFrames) {
                gL = gameBuf.getShort(i * 4).toFloat()
                gR = gameBuf.getShort(i * 4 + 2).toFloat()
            } else {
                gL = 0f
                gR = 0f
            }

            val mixedL = (gL * gameGain + mL * micGain).toInt().coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
            val mixedR = (gR * gameGain + mR * micGain).toInt().coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
            outBuf.putShort(mixedL.toShort())
            outBuf.putShort(mixedR.toShort())
        }
        return out
    }
}
