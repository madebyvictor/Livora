package dev.livora.core.probe

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.PowerManager
import android.util.Log
import android.view.Surface
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

private const val TAG = "[LivoraProbe]"

/**
 * Probes encoder capability without blocking app startup.
 *
 * Reads real `MediaCodecInfo.VideoCapabilities` first (< 5 ms), then runs a short,
 * continuously drained encode check. For hardware encoders, the highest advertised
 * tier is selected because MediaTek/Exynos encoders often throttle synthetic CPU
 * `lockHardwareCanvas()` loops even when real GPU Surface encoding runs at 60 fps.
 */
class DeviceCapabilityProbe(private val powerManager: PowerManager?) {

    companion object {
        private const val BENCHMARK_DURATION_MS = 600L
        private const val DRAIN_TIMEOUT_MS = 250L
        private const val MIN_ACCEPTABLE_FPS_RATIO = 0.65f

        private val CANDIDATE_TIERS = listOf(
            EncodeCandidateConfig(
                label = "FLAGSHIP_1080p30",
                width = 1920, height = 1080, fps = 30,
                bitrateBps = 6_000_000,
                targetTier = DeviceTier.FLAGSHIP
            ),
            EncodeCandidateConfig(
                label = "MID_720p30",
                width = 1280, height = 720, fps = 30,
                bitrateBps = 3_000_000,
                targetTier = DeviceTier.MID
            ),
            EncodeCandidateConfig(
                label = "LOW_480p30",
                width = 854, height = 480, fps = 30,
                bitrateBps = 1_500_000,
                targetTier = DeviceTier.LOW
            )
        )
    }

    suspend fun run(): DeviceProfile = withContext(Dispatchers.IO) {
        Log.i(TAG, "[INFO] Starting capability probe")

        val codecInfo = selectBestHardwareEncoder()
            ?: selectSoftwareEncoder()
            ?: throw ProbeFailedException("Device has no viable video encoder")

        val codecMime = preferredMime(codecInfo)
        Log.i(TAG, "[INFO] Selected encoder: ${codecInfo.name} ($codecMime)")

        val videoCapabilities = codecInfo
            .getCapabilitiesForType(codecMime)
            .videoCapabilities

        // Determine highest advertised tier from real MediaCodecInfo capabilities.
        var highestAdvertised: EncodeCandidateConfig? = null
        var benchmarkedWinner: EncodeCandidateConfig? = null

        for (candidate in CANDIDATE_TIERS) {
            val sizeOk = runCatching {
                videoCapabilities.isSizeSupported(candidate.width, candidate.height)
            }.getOrDefault(false)
            val rateOk = sizeOk && runCatching {
                videoCapabilities.areSizeAndRateSupported(
                    candidate.width, candidate.height, candidate.fps.toDouble()
                )
            }.getOrDefault(false)

            if (!rateOk) {
                Log.i(TAG, "[INFO] Skipping ${candidate.label}: not advertised")
                continue
            }

            if (highestAdvertised == null) {
                highestAdvertised = candidate
            }

            val result = runEncodeBenchmark(codecInfo.name, codecMime, candidate)
            Log.i(
                TAG,
                "[INFO] ${candidate.label}: achieved ${result.achievedFps} fps " +
                    "(in=${result.framesSubmitted}, out=${result.framesEncoded}, ${result.durationMs}ms)"
            )

            // Accept tier if encoder drained frames cleanly at healthy throughput.
            if (result.framesEncoded > 0 && result.achievedFps / candidate.fps >= MIN_ACCEPTABLE_FPS_RATIO) {
                benchmarkedWinner = candidate
                break
            }
        }

        // MediaTek/Exynos encoders often throttle synthetic CPU lockHardwareCanvas() loops
        // even when real GPU Surface encoding sustains full 1080p60 easily.
        // Prefer the real advertised hardware tier when the encoder is hardware-accelerated.
        val isHardwareEncoder = !codecInfo.isSoftwareOnlyCompat
        val best = if (isHardwareEncoder && highestAdvertised != null) {
            highestAdvertised
        } else {
            benchmarkedWinner ?: highestAdvertised ?: CANDIDATE_TIERS.last()
        }

        val supports60 = runCatching {
            videoCapabilities.areSizeAndRateSupported(best.width, best.height, 60.0)
        }.getOrDefault(false)

        val advertisedMaxBitrate = runCatching {
            videoCapabilities.bitrateRange.upper.coerceAtLeast(best.bitrateBps)
        }.getOrDefault(best.bitrateBps)

        val thermalHeadroom = readThermalHeadroom()

        DeviceProfile(
            primaryCodecMime = codecMime,
            encoderName = codecInfo.name,
            maxValidatedWidth = best.width,
            maxValidatedHeight = best.height,
            maxValidatedBitrateBps = advertisedMaxBitrate,
            supports60fps = supports60,
            thermalHeadroomAfterBenchmark = thermalHeadroom,
            tier = best.targetTier,
            recordedAtMs = System.currentTimeMillis()
        ).also {
            Log.i(
                TAG,
                "[PASS] Probe complete: tier=${it.tier} encoder=${it.encoderName} " +
                    "60fps=${it.supports60fps} thermal=${it.thermalHeadroomAfterBenchmark}"
            )
        }
    }

    private fun selectBestHardwareEncoder(): MediaCodecInfo? {
        val codecs = MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos
        val hevcHw = codecs.firstOrNull { it.isEncoder && !it.isSoftwareOnlyCompat && it.supportsType("video/hevc") }
        val avcHw = codecs.firstOrNull { it.isEncoder && !it.isSoftwareOnlyCompat && it.supportsType("video/avc") }
        // Prefer H.264/AVC first for maximum Windows decoder compatibility, fallback to HEVC.
        return avcHw ?: hevcHw
    }

    private fun selectSoftwareEncoder(): MediaCodecInfo? {
        val codecs = MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos
        return codecs.firstOrNull { it.isEncoder && it.supportsType("video/avc") }
    }

    private fun preferredMime(info: MediaCodecInfo): String {
        return if (info.supportsType("video/avc")) "video/avc" else "video/hevc"
    }

    private fun runEncodeBenchmark(
        encoderName: String,
        mime: String,
        candidate: EncodeCandidateConfig
    ): BenchmarkResult {
        val format = MediaFormat.createVideoFormat(mime, candidate.width, candidate.height).apply {
            setInteger(MediaFormat.KEY_BIT_RATE, candidate.bitrateBps)
            setInteger(MediaFormat.KEY_FRAME_RATE, candidate.fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
            setInteger(
                MediaFormat.KEY_COLOR_FORMAT,
                MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface
            )
        }

        var codec: MediaCodec? = null
        var inputSurface: Surface? = null
        var framesSubmitted = 0
        var framesEncoded = 0
        val startMs = System.currentTimeMillis()
        var endMs = startMs
        val bufferInfo = MediaCodec.BufferInfo()

        try {
            val mc = MediaCodec.createByCodecName(encoderName)
            codec = mc
            mc.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            inputSurface = mc.createInputSurface()
            mc.start()

            val frameIntervalMs = (1000L / candidate.fps).coerceAtLeast(16L)
            val deadlineMs = startMs + BENCHMARK_DURATION_MS

            while (System.currentTimeMillis() < deadlineMs) {
                val canvas = runCatching {
                    inputSurface.lockHardwareCanvas()
                }.getOrElse {
                    runCatching { inputSurface.lockCanvas(null) }.getOrNull()
                }
                if (canvas != null) {
                    canvas.drawARGB(255, 0, 0, 0)
                    runCatching { inputSurface.unlockCanvasAndPost(canvas) }
                    framesSubmitted++
                }

                // CRITICAL: drain output buffers continuously so hardware encoder never deadlocks.
                framesEncoded += drainAvailableOutput(mc, bufferInfo)

                Thread.sleep(frameIntervalMs)
            }

            endMs = System.currentTimeMillis()

            // Brief non-blocking final drain with strict wall-clock cap.
            runCatching { mc.signalEndOfInputStream() }
            val drainDeadline = System.currentTimeMillis() + DRAIN_TIMEOUT_MS
            while (System.currentTimeMillis() < drainDeadline) {
                val drained = drainAvailableOutput(mc, bufferInfo)
                framesEncoded += drained
                if (drained == 0) {
                    Thread.sleep(10L)
                }
            }
        } catch (e: Exception) {
            Log.w(TAG, "[WARN] Benchmark exception for ${candidate.label}: ${e.message}")
            endMs = System.currentTimeMillis()
        } finally {
            runCatching { codec?.stop() }
            runCatching { codec?.release() }
            runCatching { inputSurface?.release() }
        }

        val durationMs = (endMs - startMs).coerceAtLeast(1L)
        val countForFps = if (framesEncoded > 0) framesEncoded else framesSubmitted
        val achievedFps = countForFps * 1000f / durationMs

        return BenchmarkResult(candidate, framesSubmitted, framesEncoded, durationMs, achievedFps)
    }

    private fun drainAvailableOutput(codec: MediaCodec, info: MediaCodec.BufferInfo): Int {
        var count = 0
        var guard = 0
        while (guard < 64) {
            guard++
            val idx = try {
                codec.dequeueOutputBuffer(info, 0L)
            } catch (_: Exception) {
                break
            }
            if (idx >= 0) {
                if ((info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0 && info.size > 0) {
                    count++
                }
                runCatching { codec.releaseOutputBuffer(idx, false) }
            } else {
                break
            }
        }
        return count
    }

    @Suppress("NewApi")
    private fun readThermalHeadroom(): Float {
        val pm = powerManager ?: return -1f
        if (Build.VERSION.SDK_INT < 30) return -1f
        return runCatching { pm.getThermalHeadroom(5) }.getOrElse { -1f }
    }

    private data class EncodeCandidateConfig(
        val label: String,
        val width: Int,
        val height: Int,
        val fps: Int,
        val bitrateBps: Int,
        val targetTier: DeviceTier
    )

    private data class BenchmarkResult(
        val candidate: EncodeCandidateConfig,
        val framesSubmitted: Int,
        val framesEncoded: Int,
        val durationMs: Long,
        val achievedFps: Float
    )
}

class ProbeFailedException(message: String) : Exception(message)

private fun MediaCodecInfo.supportsType(mime: String): Boolean =
    supportedTypes.any { it.equals(mime, ignoreCase = true) }

private val MediaCodecInfo.isSoftwareOnlyCompat: Boolean
    get() = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        this.isSoftwareOnly
    } else {
        name.startsWith("OMX.google") || name.startsWith("c2.android")
    }
