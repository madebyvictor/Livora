# Chapter 29 — `v0.2.3`: Studio Desktop Audio DSP, Auto-Recovery & Zero-Copy RDNA3 AV1

## Overview

Upgrades PC game/system audio quality and resilience alongside zero-copy AMD RDNA3 `AV1` / `HEVC` / `H.264` 1080p60 and 1080p120 presets.

## 1. Studio-Grade Desktop/Game Audio (`pc_capture.rs`)

- **40 ms Jitter Pre-Buffer & Smooth Underrun Decay:** Prevents choppy/breaking game sound on Bluetooth headsets (e.g., A2DP burst delivery) by buffering 40 ms before playback resumes and smoothly decaying (`0.94x` per sample) instead of hard-chopping to `0.0`.
- **180 ms Overrun Ceiling (60 ms Trim):** Stops false overrun skips during bursty wireless loopback delivery.
- **4-Point Catmull-Rom Cubic Hermite Resampler:** Replaces linear interpolation for transparent `44.1 kHz` / `16 kHz` -> `48 kHz` resampling with near-zero CPU cost.
- **Live WASAPI Error Forwarding & Auto-Recovery:** Captures runtime `cpal` stream errors into `Console Log` and flags `needs_restart()`. Combined with a 2-second default playback device watcher in `studio_ui.rs`, switching output devices or recovering from a Bluetooth/USB glitch rebuilds WASAPI loopback automatically.
- **Unit Tests:** Added `cubic_hermite_preserves_linear_ramp_and_endpoints` and `soft_limit_is_transparent_below_knee_and_clamped_above`.

## 2. RDNA3 Zero-Copy `AV1`, `HEVC` & `120 FPS` (`encoder.rs`, `studio_ui.rs`)

Verified directly on AMD Radeon 740M + RTX 4050 hybrid laptop:

- `vsrc_amf -> h264_amf` (`1080p60`, `CBR 9M`, `ultralowlatency`, `filler_data=1`, `cfr`): `180/180` frames, ~7.8% CPU, ~88.6 MB RAM.
- `vsrc_amf -> hevc_amf` (`1080p60`, `CBR 9M`, `ultralowlatency`, `filler_data=1`, `cfr`): `180/180` frames (`1.03x`), `8.25 Mbps` steady CBR.
- `vsrc_amf -> av1_amf` (`1080p60`, `CBR 9M`, `ultralowlatency`, `filler_data=1`, `cfr`): `180/180` frames (`1.02x`), `8.27 Mbps` steady CBR.
- `vsrc_amf -> h264_amf` (`1080p120`, `CBR 18M`): `360/360` frames (`117 fps` avg).
- Added explicit **`-aac_coder twoloop`** on audio encode and omitted `-bf` on zero-copy `hevc_amf`/`av1_amf` (retaining `-bf 0` for `h264_amf`).
- Added one-click **`YouTube 1080p60 Zero-Copy (H.264)`**, **`YouTube 1080p60 Zero-Copy (AV1 RDNA3)`**, and **`1080p120 High-FPS Zero-Copy (AMD)`** presets (all with `256–320 kbps` stereo 48 kHz AAC).
