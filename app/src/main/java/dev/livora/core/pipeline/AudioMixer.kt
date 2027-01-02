package dev.livora.core.pipeline

import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * Zero-allocation stereo PCM-16LE ring-buffer mixer feeding the single-track
 * [dev.livora.core.pipeline.impl.MediaCodecAudioEncoder] for RTMP and local MP4 targets.
 *
 * Key smoothness guarantees (prevents rhythmic cutting / "railway track" artifacts):
 * - Pre-buffers [PREBUFFER_FRAMES] (40 ms) of Game audio before draining so minor thread
 *   jitter or clock drift between AudioPlaybackCapture and the hardware Mic ADC never
 *   hits zero and slams to hard silence.
 * - Uses a primitive [ShortArray] circular buffer (zero per-sample boxing / GC pauses).
 * - Applies a smooth fade-out on true underrun instead of a hard step to 0.
 * - Drops frame-aligned excess only if fill exceeds [MAX_BUFFER_FRAMES] (160 ms) to keep
 *   tight A/V lip sync during long sessions.
 */
class AudioMixer(
    @Volatile var gameGain: Float = 1.0f,
    @Volatile var micGain: Float = 1.0f
) {
    private val sampleRate = 48_000
    private val channels = 2
    private val capacityFrames = sampleRate / 2          // 500 ms stereo ring buffer
    private val capacitySamples = capacityFrames * channels
    private val prebufferSamples = (sampleRate * 40 / 1000) * channels  // 40 ms cushion
    private val maxBufferSamples = (sampleRate * 160 / 1000) * channels // 160 ms drift cap
    private val targetTrimSamples = (sampleRate * 60 / 1000) * channels // trim smoothly to 60 ms

    private val lock = Any()
    private val ring = ShortArray(capacitySamples)
    private var readIdx = 0
    private var writeIdx = 0
    private var availableSamples = 0
    private var primed = false
    private var underrunSamples = 0
    private val maxUnderrunBeforeReprime = (sampleRate * 25 / 1000) * channels // 25 ms sustained emptiness
    private var lastGameL = 0f
    private var lastGameR = 0f

    fun submitGameStereoPcm(pcmData: ByteArray) {
        val sampleCount = pcmData.size / 2
        val alignedCount = sampleCount and 1.inv() // always L/R frame-aligned
        if (alignedCount <= 0) return

        val buf = ByteBuffer.wrap(pcmData).order(ByteOrder.LITTLE_ENDIAN)
        synchronized(lock) {
            for (i in 0 until alignedCount) {
                ring[writeIdx] = buf.getShort(i * 2)
                writeIdx++
                if (writeIdx >= capacitySamples) writeIdx = 0
                if (availableSamples < capacitySamples) {
                    availableSamples++
                } else {
                    // Advance read pointer by 1 sample (caller aligns pairs below)
                    readIdx++
                    if (readIdx >= capacitySamples) readIdx = 0
                }
            }
            // Keep readIdx on an even L/R boundary and bound total drift.
            if (availableSamples > maxBufferSamples) {
                val toDrop = (availableSamples - targetTrimSamples) and 1.inv()
                if (toDrop > 0) {
                    readIdx = (readIdx + toDrop) % capacitySamples
                    availableSamples -= toDrop
                }
            }
            if (!primed && availableSamples >= prebufferSamples) {
                primed = true
            }
        }
    }

    /**
     * Mix a newly arrived mic chunk (mono or stereo) with buffered game stereo samples.
     */
    fun mixWithMic(micPcm: ByteArray, micChannels: Int): ByteArray {
        val ch = micChannels.coerceAtLeast(1)
        val micFrames = micPcm.size / (ch * 2)
        if (micFrames <= 0) return ByteArray(0)

        val out = ByteArray(micFrames * 4)
        val outBuf = ByteBuffer.wrap(out).order(ByteOrder.LITTLE_ENDIAN)
        val micBuf = ByteBuffer.wrap(micPcm).order(ByteOrder.LITTLE_ENDIAN)
        val gGain = gameGain
        val mGain = micGain

        synchronized(lock) {
            for (i in 0 until micFrames) {
                val mL = micBuf.getShort(i * ch * 2).toFloat()
                val mR = if (ch >= 2) micBuf.getShort(i * ch * 2 + 2).toFloat() else mL

                val gL: Float
                val gR: Float
                if (primed && availableSamples >= 2) {
                    gL = ring[readIdx].toFloat()
                    readIdx++
                    if (readIdx >= capacitySamples) readIdx = 0
                    gR = ring[readIdx].toFloat()
                    readIdx++
                    if (readIdx >= capacitySamples) readIdx = 0
                    availableSamples -= 2
                    underrunSamples = 0
                    lastGameL = gL
                    lastGameR = gR
                } else {
                    // Decay smoothly on brief underrun; only re-arm 40 ms prebuffer after >25 ms empty.
                    lastGameL *= 0.94f
                    lastGameR *= 0.94f
                    gL = lastGameL
                    gR = lastGameR
                    underrunSamples += 2
                    if (primed && underrunSamples >= maxUnderrunBeforeReprime) {
                        primed = false
                        underrunSamples = 0
                    }
                }

                val rawL = (gL * gGain + mL * mGain) / 32768.0
                val rawR = (gR * gGain + mR * mGain) / 32768.0
                // Knee soft limiter: transparent below 0.95 (no gain loss/distortion on normal audio),
                // smoothly tanh-clamped above 0.95 when game + mic peak together.
                val mixedL = (softLimit(rawL) * 32767.0).toInt()
                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                val mixedR = (softLimit(rawR) * 32767.0).toInt()
                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                outBuf.putShort(i * 4, mixedL.toShort())
                outBuf.putShort(i * 4 + 2, mixedR.toShort())
            }
        }
        return out
    }

    fun clear() {
        synchronized(lock) {
            readIdx = 0
            writeIdx = 0
            availableSamples = 0
            primed = false
            underrunSamples = 0
            lastGameL = 0f
            lastGameR = 0f
        }
    }

    private fun softLimit(x: Double): Double = when {
        // C1-smooth knee: f(0.95)=0.95 and f'(0.95+)=1.0 (matches linear region slope).
        x > 0.95 -> 0.95 + kotlin.math.tanh((x - 0.95) / 0.05) * 0.05
        x < -0.95 -> -0.95 + kotlin.math.tanh((x + 0.95) / 0.05) * 0.05
        else -> x
    }
}
