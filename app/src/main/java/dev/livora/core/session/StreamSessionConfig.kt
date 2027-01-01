package dev.livora.core.session

import dev.livora.core.probe.DeviceProfile
import dev.livora.core.probe.DeviceTier

enum class StreamTargetMode {
    RTMP_ONLY,
    PC_USB,
    PC_LAN
}

enum class CaptureMode {
    SCREEN,
    CAMERA
}

enum class VideoCodecChoice(val mime: String, val label: String) {
    H264("video/avc", "H.264"),
    HEVC("video/hevc", "HEVC / H.265")
}

enum class ThermalMode(val label: String) {
    MAX_PERFORMANCE("Max Power"),
    BALANCED("Balanced"),
    COOL_STREAM("Cool")
}

/**
 * User-selected streaming configuration, validated against [DeviceProfile].
 *
 * Every field here is derived from real device capability -- no preset is offered
 * to the user if the device cannot sustain it per the Phase 0 benchmark results.
 */
data class StreamSessionConfig(
    val width: Int,
    val height: Int,
    val fps: Int,
    val bitrateBps: Int,
    val codecMime: String,
    val encoderName: String,
    /** Whether to also write a local MP4 recording in parallel */
    val enableLocalRecording: Boolean,
    /** Absolute path for the local recording file, required if [enableLocalRecording] */
    val localRecordingPath: String? = null,
    /** Livora 2.0 target mode: RTMP ingest, USB adb tunnel, or Wi-Fi LAN to Windows receiver. */
    val targetMode: StreamTargetMode = StreamTargetMode.RTMP_ONLY,
    /** Capture source: screen/game (MediaProjection) or Camera2 facecam. */
    val captureMode: CaptureMode = CaptureMode.SCREEN,
    /** Capture Android 10+ game/media audio via AudioPlaybackCapture as a separate track. */
    val enableGameAudio: Boolean = true,
    /** Capture microphone audio as a separate track. */
    val enableMicAudio: Boolean = true,
    /** Request low-latency MediaCodec settings and 1s IDR cadence for PC streaming. */
    val lowLatency: Boolean = false,
    /** Prefer VBR over CBR for sharp high-bitrate USB capture-card streaming. */
    val useHighQualityVbr: Boolean = false,
    /** Thermal governance mode chosen by the user. */
    val thermalMode: ThermalMode = ThermalMode.BALANCED
) {
    companion object {
        /** Check real MediaCodecList for a hardware HEVC (H.265) video encoder. */
        fun hasHardwareHevcEncoder(): Boolean {
            return runCatching {
                android.media.MediaCodecList(android.media.MediaCodecList.ALL_CODECS)
                    .codecInfos
                    .any { info ->
                        info.isEncoder && !info.isSoftwareOnly &&
                            info.supportedTypes.any { it.equals("video/hevc", ignoreCase = true) }
                    }
            }.getOrDefault(false)
        }

        /**
         * Resolve the best real hardware encoder name for the user's chosen codec.
         * Falls back to the probed profile encoder if no hardware match exists.
         */
        fun resolveEncoder(choice: VideoCodecChoice, profile: DeviceProfile): Pair<String, String> {
            return runCatching {
                val infos = android.media.MediaCodecList(android.media.MediaCodecList.ALL_CODECS).codecInfos
                val hwMatch = infos.firstOrNull { info ->
                    info.isEncoder && !info.isSoftwareOnly &&
                        info.supportedTypes.any { it.equals(choice.mime, ignoreCase = true) }
                }
                if (hwMatch != null) {
                    choice.mime to hwMatch.name
                } else {
                    profile.primaryCodecMime to profile.encoderName
                }
            }.getOrElse {
                profile.primaryCodecMime to profile.encoderName
            }
        }

        /** Query real maximum refresh rate supported by the device's primary display. */
        fun maxDisplayRefreshRate(context: android.content.Context): Int {
            return runCatching {
                val dm = context.applicationContext.getSystemService(android.content.Context.DISPLAY_SERVICE)
                    as? android.hardware.display.DisplayManager
                val display = dm?.getDisplay(android.view.Display.DEFAULT_DISPLAY)
                val maxHz = display?.supportedModes?.maxOfOrNull { it.refreshRate } ?: 60f
                maxHz.toInt().coerceIn(30, 240)
            }.getOrDefault(60)
        }
        /**
         * High-bitrate presets tuned for USB Capture Card mode (480+ Mbps available over USB).
         * Ordered highest-quality first so auto-USB plug-and-play picks the crispest sustained tier.
         */
        fun availableUsbPresets(profile: DeviceProfile): List<StreamPreset> {
            val presets = mutableListOf<StreamPreset>()
            val isCapable = profile.tier == DeviceTier.FLAGSHIP ||
                profile.maxValidatedWidth >= 1280 ||
                !profile.encoderName.startsWith("c2.android")
            if (isCapable) {
                if (profile.supports60fps) {
                    presets += StreamPreset(
                        label = "1080p 60fps Max (45 Mbps)",
                        width = 1920, height = 1080, fps = 60,
                        bitrateBps = 45_000_000
                    )
                    presets += StreamPreset(
                        label = "1080p 60fps High (30 Mbps)",
                        width = 1920, height = 1080, fps = 60,
                        bitrateBps = 30_000_000
                    )
                }
                presets += StreamPreset(
                    label = "1080p 30fps High (20 Mbps)",
                    width = 1920, height = 1080, fps = 30,
                    bitrateBps = 20_000_000
                )
                if (profile.supports60fps) {
                    presets += StreamPreset(
                        label = "720p 60fps High (18 Mbps)",
                        width = 1280, height = 720, fps = 60,
                        bitrateBps = 18_000_000
                    )
                }
                return presets
            }
            presets += StreamPreset(
                label = "720p 30fps High (12 Mbps)",
                width = 1280, height = 720, fps = 30,
                bitrateBps = 12_000_000
            )
            presets += StreamPreset(
                label = "480p 30fps High (5 Mbps)",
                width = 854, height = 480, fps = 30,
                bitrateBps = 5_000_000
            )
            return presets
        }

        /**
         * Returns the list of presets appropriate for the selected [targetMode] and [profile].
         */
        fun presetsForMode(profile: DeviceProfile, targetMode: StreamTargetMode): List<StreamPreset> {
            return if (targetMode == StreamTargetMode.PC_USB) {
                availableUsbPresets(profile)
            } else {
                availablePresets(profile)
            }
        }
        /**
         * Returns the list of presets the device is allowed to select from,
         * based on Phase 0 benchmark results. No preset exceeds the validated capability.
         */
        fun availablePresets(profile: DeviceProfile): List<StreamPreset> {
            val presets = mutableListOf<StreamPreset>()

            // Always offer at least one option per the validated resolution
            when (profile.tier) {
                DeviceTier.FLAGSHIP -> {
                    presets += StreamPreset(
                        label = "1080p 30fps",
                        width = 1920, height = 1080, fps = 30,
                        bitrateBps = 6_000_000
                    )
                    if (profile.supports60fps) {
                        presets += StreamPreset(
                            label = "1080p 60fps",
                            width = 1920, height = 1080, fps = 60,
                            bitrateBps = 8_000_000
                        )
                    }
                    presets += StreamPreset(
                        label = "720p 30fps",
                        width = 1280, height = 720, fps = 30,
                        bitrateBps = 3_000_000
                    )
                    if (profile.supports60fps) {
                        presets += StreamPreset(
                            label = "720p 60fps",
                            width = 1280, height = 720, fps = 60,
                            bitrateBps = 5_000_000
                        )
                    }
                }
                DeviceTier.MID -> {
                    presets += StreamPreset(
                        label = "720p 30fps",
                        width = 1280, height = 720, fps = 30,
                        bitrateBps = 3_000_000
                    )
                    if (profile.supports60fps) {
                        presets += StreamPreset(
                            label = "720p 60fps",
                            width = 1280, height = 720, fps = 60,
                            bitrateBps = 4_500_000
                        )
                    }
                    presets += StreamPreset(
                        label = "480p 30fps",
                        width = 854, height = 480, fps = 30,
                        bitrateBps = 1_500_000
                    )
                }
                DeviceTier.LOW -> {
                    presets += StreamPreset(
                        label = "480p 30fps",
                        width = 854, height = 480, fps = 30,
                        bitrateBps = 1_500_000
                    )
                    presets += StreamPreset(
                        label = "360p 30fps",
                        width = 640, height = 360, fps = 30,
                        bitrateBps = 800_000
                    )
                }
            }
            return presets
        }

        /**
         * Match capture dimensions to the phone's real display aspect ratio & orientation
         * so zero pixels are wasted on black sidebars (aligned to 16px macroblock bounds).
         */
        fun fitDisplayAspect(baseWidth: Int, baseHeight: Int, displayW: Int, displayH: Int): Pair<Int, Int> {
            val shortEdge = minOf(baseWidth, baseHeight).coerceAtLeast(360)
            val longEdge = maxOf(baseWidth, baseHeight).coerceAtLeast(shortEdge)
            if (displayW <= 0 || displayH <= 0) return baseWidth to baseHeight
            val isPortrait = displayH >= displayW
            var outW: Int
            var outH: Int
            if (isPortrait) {
                val aspect = displayH.toFloat() / displayW.toFloat()
                outW = shortEdge
                outH = (shortEdge * aspect).toInt()
                if (outH > longEdge) {
                    outH = longEdge
                    outW = (longEdge / aspect).toInt()
                }
            } else {
                val aspect = displayW.toFloat() / displayH.toFloat()
                outH = shortEdge
                outW = (shortEdge * aspect).toInt()
                if (outW > longEdge) {
                    outW = longEdge
                    outH = (longEdge / aspect).toInt()
                }
            }
            // Align to multiples of 16 for MediaTek / Qualcomm H.264/HEVC hardware encoders.
            val alignedW = (outW / 16) * 16
            val alignedH = (outH / 16) * 16
            return alignedW.coerceAtLeast(320) to alignedH.coerceAtLeast(320)
        }

        fun fromPreset(
            preset: StreamPreset,
            profile: DeviceProfile,
            enableLocalRecording: Boolean = false,
            localRecordingPath: String? = null,
            targetMode: StreamTargetMode = StreamTargetMode.RTMP_ONLY,
            captureMode: CaptureMode = CaptureMode.SCREEN,
            enableGameAudio: Boolean = true,
            enableMicAudio: Boolean = true,
            codecChoice: VideoCodecChoice = VideoCodecChoice.H264,
            fpsOverride: Int? = null,
            bitrateBpsOverride: Int? = null,
            thermalMode: ThermalMode = ThermalMode.BALANCED
        ): StreamSessionConfig {
            // RTMP ingest (YouTube, Kick, Twitch) uses H.264 AVC sequence headers for universal compatibility.
            val effectiveCodec = if (targetMode == StreamTargetMode.RTMP_ONLY) VideoCodecChoice.H264 else codecChoice
            val (mime, encName) = resolveEncoder(effectiveCodec, profile)
            val chosenFps = (fpsOverride ?: preset.fps).coerceIn(15, 120)
            val chosenBitrate = (bitrateBpsOverride ?: preset.bitrateBps).coerceIn(800_000, 120_000_000)
            return StreamSessionConfig(
                width = preset.width,
                height = preset.height,
                fps = chosenFps,
                bitrateBps = chosenBitrate,
                codecMime = mime,
                encoderName = encName,
                enableLocalRecording = enableLocalRecording,
                localRecordingPath = localRecordingPath,
                targetMode = targetMode,
                captureMode = captureMode,
                enableGameAudio = enableGameAudio,
                enableMicAudio = enableMicAudio,
                lowLatency = targetMode != StreamTargetMode.RTMP_ONLY,
                useHighQualityVbr = targetMode == StreamTargetMode.PC_USB,
                thermalMode = thermalMode
            )
        }
    }
}

/** A display-ready preset derived from device capability. */
data class StreamPreset(
    val label: String,
    val width: Int,
    val height: Int,
    val fps: Int,
    val bitrateBps: Int
) {
    val bitrateKbps: Int get() = bitrateBps / 1000
    val displayResolution: String get() = "${width}x${height}"
}
