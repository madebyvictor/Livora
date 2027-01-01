# Chapter 09 -- Phase 4A: Unlocked FPS, HEVC, Power/Thermal Modes & SPS Safety

**Date:** 2027-01-01
**Device Verified:** Motorola Edge 40 Neo (Android 15 / API 35, MediaTek Dimensity 7030, `c2.mtk.avc.encoder`, 144 Hz panel)

---

## Overview

Phase 4A unlocks full user control over encoder performance without artificial paywalls or caps, repairs an inverted Android API 30+ `getThermalHeadroom()` threshold bug discovered during a 4.5-minute BGMI stress test, and adds HEVC (H.265) support end-to-end across Android and Windows PC.

---

## Key Changes

### 1. User-Controlled Performance & Power (Android)
- **`StreamSessionConfig.kt`**:
  - Added `VideoCodecChoice` (`H264`, `HEVC`) with real `MediaCodecList` hardware encoder detection (`hasHardwareHevcEncoder()`, `resolveEncoder()`).
  - Added `ThermalMode` (`MAX_PERFORMANCE`, `BALANCED`, `COOL_STREAM`).
  - Added `maxDisplayRefreshRate(context)` probing real `Display.DEFAULT_DISPLAY.supportedModes`.
  - Extended `fromPreset(...)` with `codecChoice`, `fpsOverride` (up to `120 fps`), `bitrateBpsOverride` (up to `120 Mbps`), and `thermalMode`.
- **`StreamViewModel.kt`, `StreamConfigScreen.kt`, `MainActivity.kt`**:
  - Added Codec toggle (`H.264` / `HEVC (Cooler)` -- disabled cleanly when hardware lacks HEVC), unlocked FPS chips (`30` / `60` / `90` / `120`), `5–100 Mbps` USB/LAN bitrate slider, and `Max Power` / `Balanced` / `Cool` thermal mode selector.

### 2. Fixed Inverted Android API 30+ Thermal Headroom (`ThermalGovernor.kt`)
- Live BGMI testing showed Android API 30+ `PowerManager.getThermalHeadroom()` increases as the device heats up (`0.0` = cool, `~0.8` = warm, `1.0` = throttling threshold, `1.05` = active throttling).
- Previous logic compared `headroom <= 0.65`, which was inverted relative to the live OS scale.
- Normalized API 29 and API 30+ onto the same ascending scale and wired the user's `ThermalMode`:
  - **`MAX_PERFORMANCE`:** Never throttles bitrate or FPS automatically; warns only at `>= 1.05`.
  - **`BALANCED`:** Steps overlays at `>= 0.90`, bitrate (`* 0.72`) at `>= 0.98`, warns at `>= 1.10`.
  - **`COOL_STREAM`:** Steps overlays at `>= 0.80`, bitrate (`* 0.60`) at `>= 0.90`, FPS cap notice at `>= 1.02`.

### 3. Audio Polish & Bluetooth Hands-Free Detection
- **`MicAudioCapture.kt`**: Switched from `AudioSource.VOICE_COMMUNICATION` to `AudioSource.MIC` (fallback `CAMCORDER`) so Android never forces call-mode DSP or Bluetooth HFP/SCO mono routing.
- **`livora-audio/src/lib.rs` & `livora-desktop/src/main.rs`**: Added active output endpoint reporting (`Out: <device> (<Hz> <ch>)`) and an amber warning whenever Windows selects a `Hands-Free`, mono, or `<=16 kHz` call-mode endpoint.

### 4. HEVC SPS Auto-Alignment & 100 Mbps PC Controls (`livora-pc`)
- **`livora-video/src/lib.rs`**: Added `parse_hevc_sps_dimensions()` (NAL type 33 RBSP parser with conformance window cropping) and unified `parse_video_sps_dimensions(codec, data)`.
- **`livora-core/src/lib.rs`**: Auto-aligns the decoder from real SPS dimensions for both H.264 and HEVC streams, preventing aspect squishing and NV12 stride corruption during live rotation.
- **`livora-desktop/src/main.rs`**: Expanded live bitrate chips to `15M / 30M / 45M / 60M / 80M / 100M`.
