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
    val useHighQualityVbr: Boolean = false
) {
    companion object {
        /**
         * High-bitrate presets tuned for USB Capture Card mode (480+ Mbps available over USB).
         * Ordered highest-quality first so auto-USB plug-and-play picks the crispest sustained tier.
         */
        fun availableUsbPresets(profile: DeviceProfile): List<StreamPreset> {
            val presets = mutableListOf<StreamPreset>()
            when (profile.tier) {
                DeviceTier.FLAGSHIP -> {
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
                }
                DeviceTier.MID -> {
                    if (profile.supports60fps) {
                        presets += StreamPreset(
                            label = "720p 60fps High (20 Mbps)",
                            width = 1280, height = 720, fps = 60,
                            bitrateBps = 20_000_000
                        )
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
                }
                DeviceTier.LOW -> {
                    presets += StreamPreset(
                        label = "480p 30fps High (4 Mbps)",
                        width = 854, height = 480, fps = 30,
                        bitrateBps = 4_000_000
                    )
                    presets += StreamPreset(
                        label = "360p 30fps (2 Mbps)",
                        width = 640, height = 360, fps = 30,
                        bitrateBps = 2_000_000
                    )
                }
            }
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

        fun fromPreset(
            preset: StreamPreset,
            profile: DeviceProfile,
            enableLocalRecording: Boolean = false,
            localRecordingPath: String? = null,
            targetMode: StreamTargetMode = StreamTargetMode.RTMP_ONLY,
            captureMode: CaptureMode = CaptureMode.SCREEN,
            enableGameAudio: Boolean = true,
            enableMicAudio: Boolean = true
        ) = StreamSessionConfig(
            width = preset.width,
            height = preset.height,
            fps = preset.fps,
            bitrateBps = preset.bitrateBps,
            codecMime = profile.primaryCodecMime,
            encoderName = profile.encoderName,
            enableLocalRecording = enableLocalRecording,
            localRecordingPath = localRecordingPath,
            targetMode = targetMode,
            captureMode = captureMode,
            enableGameAudio = enableGameAudio,
            enableMicAudio = enableMicAudio,
            lowLatency = targetMode != StreamTargetMode.RTMP_ONLY,
            useHighQualityVbr = targetMode == StreamTargetMode.PC_USB
        )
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
