package dev.livora.core.pipeline

import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Lightweight PCM-16LE stereo mixer used only to feed the single-track
 * [dev.livora.core.pipeline.impl.MediaCodecAudioEncoder] for RTMP/MP4 targets.
 *
 * Uses a bounded FIFO queue for Game audio so timing jitter between Game and Mic
 * `AudioRecord` threads does not drop whole chunks or inject silence gaps.
 *
 * PC streaming ([dev.livora.core.pipeline.impl.TcpLanMuxer]) always receives
 * the unmixed Game and Mic tracks separately.
 */
class AudioMixer(
    @Volatile var gameGain: Float = 1.0f,
    @Volatile var micGain: Float = 1.0f
) {
    private val gameLock = Any()
    private val maxBufferedSamples = 48_000 * 2 // 1 second stereo @ 48 kHz
    private val gameQueue = ArrayDeque<Short>(4096)

    fun submitGameStereoPcm(pcmData: ByteArray) {
        if (pcmData.size < 2) return
        val buf = ByteBuffer.wrap(pcmData).order(ByteOrder.LITTLE_ENDIAN)
        val samples = pcmData.size / 2
        synchronized(gameLock) {
            for (i in 0 until samples) {
                if (gameQueue.size >= maxBufferedSamples) {
                    gameQueue.removeFirst()
                }
                gameQueue.addLast(buf.getShort(i * 2))
            }
        }
    }

    /**
     * Mix a newly arrived mic chunk (mono or stereo) with queued game stereo samples.
     */
    fun mixWithMic(micPcm: ByteArray, micChannels: Int): ByteArray {
        val ch = micChannels.coerceAtLeast(1)
        val micFrames = micPcm.size / (ch * 2)
        if (micFrames <= 0) return ByteArray(0)

        val out = ByteArray(micFrames * 4)
        val outBuf = ByteBuffer.wrap(out).order(ByteOrder.LITTLE_ENDIAN)
        val micBuf = ByteBuffer.wrap(micPcm).order(ByteOrder.LITTLE_ENDIAN)

        synchronized(gameLock) {
            for (i in 0 until micFrames) {
                val mL = micBuf.getShort(i * ch * 2).toFloat()
                val mR = if (ch >= 2) micBuf.getShort(i * ch * 2 + 2).toFloat() else mL

                val gL = if (gameQueue.isNotEmpty()) gameQueue.removeFirst().toFloat() else 0f
                val gR = if (gameQueue.isNotEmpty()) gameQueue.removeFirst().toFloat() else 0f

                val mixedL = (gL * gameGain + mL * micGain).toInt()
                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                val mixedR = (gR * gameGain + mR * micGain).toInt()
                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                outBuf.putShort(mixedL.toShort())
                outBuf.putShort(mixedR.toShort())
            }
        }
        return out
    }

    fun clear() {
        synchronized(gameLock) {
            gameQueue.clear()
        }
    }
}
