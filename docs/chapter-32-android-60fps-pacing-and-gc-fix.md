# Chapter 32 — `v0.2.7`: Android Locked 60 FPS Deadline Pacing & GC Thrashing Fix

## Summary

`v0.2.7` fixes the Android `45–47 fps` encoding ceiling, `16–28 fps` gameplay dips, and `300–671 ms` ART garbage-collection pauses observed during live `1080p60` YouTube streaming.

## Root Cause (Live `v0.2.5` Telemetry)

Across `367` 1-second samples from a live `1080p60` (`8 Mbps`) stream on Motorola Edge 40 Neo (`c2.mtk.avc.encoder`, `BALANCED` mode):

- **Actual FPS:** average `45.4 fps`, median `47.5 fps`, max `52.5 fps` (never hit `60 fps` once). `47 / 367` seconds (`12.8%`) fell below `40 fps` and `15` seconds fell below `30 fps` (worst dips: `16.9–21.7 fps`).
- **GC & UI hitches:** `ReplayBuffer` retained up to `30 s / 48 MB` of `20–50 KB` encoded video frames in ART's Large Object Space (LOS) on a `~76 MB` standard heap, forcing mark-compact sweeps freeing `27–29 MB` every `15–20 s` (`312 ms`, `344 ms`, `519 ms`, `562 ms`, and `671 ms` GC pauses) and `31–66` skipped main-thread frames.
- **Pacing bug:** `StreamSession.glRenderRunnable` called `glHandler.postDelayed(this, 16)` *after* `compositor.renderFrame()` completed (`~4 ms`), resulting in a `~20 ms` frame period (`~47–50 fps` ceiling) on a default-priority `HandlerThread`.
- **Encoder clock hint missing in RTMP mode:** `MediaCodecVideoEncoder` only set `KEY_PRIORITY = 0` and `KEY_OPERATING_RATE = config.fps` when `lowLatency = true`, leaving MediaTek's hardware encoder without a real-time `60 fps` operating-rate hint during RTMP streaming.

## Changes in `v0.2.7`

1. **`StreamSession.kt`:**
   - Replaced post-render `postDelayed(16)` with nanosecond deadline pacing (`frameIntervalNs = 1_000_000_000L / fps`) with 2-frame stall reset (no catch-up bursts).
   - Elevated `livora-gl-render` `HandlerThread` to `Process.THREAD_PRIORITY_DISPLAY` (lighter than `THREAD_PRIORITY_AUDIO` so audio capture is unaffected).
2. **`ReplayBuffer.kt` & `UserGuideScreen.kt`:**
   - Tightened default `ReplayBuffer` cap from `30 s / 48 MB` to `15 s / 16 MB` (preserving the full `10 s` reconnect flush and `15 s` instant clips while cutting live LOS heap retention by 67%).
   - Updated the in-app User Guide description to match `15s / 16 MB`.
3. **`AndroidManifest.xml`:**
   - Enabled `android:largeHeap="true"` so ART stops panic-GCing at `~76 MB` during `1080p60` hardware streaming.
4. **`MediaCodecVideoEncoder.kt`:**
   - Always apply `KEY_PRIORITY = 0` (real-time) and `KEY_OPERATING_RATE = config.fps` whenever `!safeBaseline` (keeping `KEY_LOW_LATENCY = 1` gated to `lowLatency` mode for RTMP quality).

## Verification Plan

- Confirm GitHub Actions `build-android` and `build-windows` pass on tag `v0.2.7`.
- Sync `v0.2.7` binaries and `version.json` to `livora.atlasresearchlabs.online` and local `Livora-2.0/`.
- Upgrade the connected Android device and verify both steady `~58–60 fps` encoding, minimal GC pauses, and locked `CLOCK_MONOTONIC` `avDiffMs` from `v0.2.6`.
